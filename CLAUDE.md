# Sash — project rules

Permanent record for every session. These rules override defaults. Do not
change this file without the owner's approval.

## Project

- Sash is a Wayland desktop environment written in Rust.
- Repository: `sash`. Crates:
  - `sash-wm` — the compositor, built on Smithay.
  - `sash-ui` — the first-party UI toolkit (built from M17).
  - `sash-text` — shaping, glyph cache and CPU rasterisation, no Wayland
    or UI code; sash-ui depends on it (approved by the owner after M12;
    created in M14, not before).
  - `sash-shell` — the dock and the launcher, one process (approved by
    the owner after M16; created when the dock is built, E6, not before).
  - `sash-settings` — the Settings app (approved by name after M16;
    created later, not before).
  - `sash-files` — the Files app (approved by the owner, 2026-12-13; see
    "Files").
  - `sash-software` — the Software app, an app store for Flatpak
    (approved by the owner, 2026-12-14; see "Software").
  - `sash-text-editor` — the Text Editor (approved by the owner,
    2026-12-14; see "Text Editor").
  - `sash-gallery` — the Gallery app, photos and videos (approved by the
    owner, 2026-12-15; see "Gallery").
  - `sash-system-monitor` — the System monitor (approved by the owner,
    2026-12-15; see "System monitor").
  - `sash-calculator` — the Calculator (approved by the owner, 2026-12-15;
    see "Calculator").
  - `sash-calendar` — the Calendar (approved by the owner, 2026-12-23; see
    "Calendar").
  - `sash-terminal` — the Terminal (approved by the owner, 2026-12-26; see
    "Terminal").
  - `sash-dm` — the display manager, a root daemon (approved by the owner,
    2026-12-23; see "Display manager"). Its library is only the wire format
    sash-shell shares; it depends on libc and nix only (tools/check-deps.sh).
  - `sash-theme` — the theme tokens of docs/design.md (dark and light),
    the appearance choice and the contrast maths, with no dependencies
    (approved by the owner in M18b). sash-wm and sash-ui both take every
    colour from it.
- Dependencies between them (owner, after M16): sash-wm never depends
  on sash-ui as a normal or build dependency; a dev-dependency used by
  tests only is allowed. sash-ui never depends on sash-wm (no cycle).
  sash-text and sash-theme are the only crates shared by sash-wm and
  sash-ui (sash-theme: owner, M18b). Enforced by
  tools/check-release.sh (run by tools/check-all.sh).
- Do not create any other crate without asking first.
- Development platform: Arch Linux. Target distro: Debian 13 (trixie).
- Packaging is paused (owner, 2026-12-13): no .deb for now; the focus is on making
  Sash work well first. The notes below about what the .deb would depend on stay as
  a record for when it resumes. Building with what trixie ships is unchanged.
  Everything must build and run with what trixie ships (see "Target
  constraints").
- Debian comes later (owner, 2026-12-26): no debian:trixie build after a step, superseding
  the lines below that ask for one, until the desktop is mostly done and the owner says so.
  The login test in the virtual machine stays.
- Arch packages (owner, 2026-12-27; lifts the pause above for Arch only):
  docs/arch-packages-investigation.md, its recommendations accepted. An own pacman repository,
  one package per app, `sash-core`, the metapackage `sash-desktop`, `sash-dm` optional (it
  enables nothing), all at one version. Settings > Updates gets "Update everything" (a fixed
  systemd unit running `pacman -Syu`; no root code of Sash's own). The signing key is the owner's
  alone and never on a server; only the owner releases and uploads; no server address in this
  repository; no access log. At most one release a week but for major bugs and security. Tests of
  installing and updating in a virtual machine are allowed. Steps in that document's order, a
  stop after each.
- Packages, as built: `packaging/arch`, only through `tools/build-packages.sh OUTDIR [COMMIT]`
  (rootless podman, pinned image and snapshot), never makepkg on the host.
  `tools/check-packages.sh DIR` must pass before a release. A new installed file goes into
  tools/install-sash.sh and the PKGBUILD, or on `LEFT_OUT` in packages.py with a reason. The
  version is in Cargo.toml and `pkgver` only. Install scripts never enable, start or stop anything.
- Before a release also the test on a new Arch (`tools/vm/arch-iso.sh`, `tools/vm/arch.py`), with a
  throwaway key. `tools/release.sh` and `tools/release-key.sh` are run by the owner only
  (docs/release.md); the upload login is in `~/.config/sash-release`, never here.
- `tools/get-sash.sh` (owner, 2026-12-27) installs Sash on Arch in one command, fetched from GitHub's
  main, never from the packages' server: the key's fingerprint is in it, the address is its argument.
  It installs oo7 without asking, never gnome-keyring, and leaves a keyring service already there
  alone. The packages' web address stands in the root README.md only (owner); change it there first
  when it changes.
  After installing it starts `polkit-agent-helper.socket` once when that is installed and not running
  (owner, 2026-12-28), never enables it, and says to restart when that fails; the packages' install
  scripts and tools/install-sash.sh still start nothing.
- Update everything (owner, 2026-12-28): Settings > Updates starts `sash-update.service` (one fixed
  `pacman -Syu --noconfirm`, never enabled) through polkit; nothing the caller says reaches it. No
  update of Sash alone, no check in the background, no Cancel. It looks with `checkupdates` when the
  page opens, at most once an hour (PROPOSAL). A conflict, or a package that no longer fits, stops it
  with nothing changed; a replacement is shown first. pacman's output and package names are client
  text. `sash-core` depends on pacman-contrib and fakeroot for it; paccache.timer stays off. Tests use
  stand-ins, never the host's pacman, polkit or systemd. Details: docs/plan.md ("Update everything in
  Settings").
- Before a release also `tools/vm/arch.py`'s runs "settings", "updated" and "firewall".
- `tools/switch-to-packages.sh` moves a computer from tools/install-sash.sh to the packages and
  back; install-sash.sh refuses while they are installed, unless `--over-packages`.
- zbus is Sash's own copy of 5.19.0 with a fix for RUSTSEC-2026-0724 (owner, 2026-12-27):
  third_party/zbus, for the whole tree; third_party/README.md says what was changed. It goes when a
  fixed zbus 5 exists or AccessKit has moved to 6.9. cargo-deny does not check it: look at
  rustsec.org for zbus before each release.

## Names

- Use only: sash, sash-wm, sash-ui, sash-text, sash-theme, sash-shell,
  sash-settings, sash-files, sash-software, sash-text-editor, sash-gallery,
  sash-system-monitor, sash-calculator, sash-calendar, sash-terminal (owner, 2026-12-26),
  sash-dm (owner, 2026-12-23),
  sash-greeter (a binary of sash-shell; owner, 2026-12-16).
- `start-sash` (owner, 2026-12-27) is the command that starts Sash from a text console: a script,
  no options, the one exception to sash-<role>. Details: docs/plan.md ("start-sash").
- Binary names are sash-<role> (owner, after M16); what the user sees is
  the plain name (the dock, the launcher, Settings).
- First-party apps get plain, unbranded names: Settings, Files,
  Text Editor, etc. No "Sash Files", no invented product names.

## Window management

- Exactly two window modes: **BSP tiling** and **floating**.
- Both sit behind one layout trait.
- Never add a third mode (no stacking/tabbed/monocle/scrolling, etc.).
- Window state is tiled or floating, per window. Still exactly two
  modes, one Layout trait.
- The per-monitor default mode (tiled or floating) decides how new
  windows start. It is the existing "per-monitor default mode" setting,
  not a new one. Do not add other settings.
- Bulk actions per monitor: float all, tile all. Each has a keybind.
- Toggling is lossless: the BSP tree is kept while windows float, and
  each window remembers its last floating rectangle. Float-all starts
  from the current tiled rectangles; tile-all restores the tree.
- Dialogs, transients (xdg parent), splash and fixed-size windows float
  and center over their parent regardless of the default mode. They
  carry a separate "forced floating" flag; tile-all never touches them.
- When a window floats, its sibling takes the freed space and the
  window keeps its leaf as a placeholder. Placeholders take no space.
  Geometry is computed over tiled leaves only. Re-tiling returns the
  window to its leaf (superseded in part, owner 2026-12-16: a window the user
  moved while floating tiles where it is; see "Moving tiles").
- A new window opened while the default mode is floating gets a
  placeholder leaf next to the focused leaf, so nothing else moves.
- Closing a floating window removes its placeholder; its sibling takes
  the parent's place.

## Window manager requirements (owner, after the design phase)

- Decided, not built yet (docs/plan.md, "Window manager requirements,
  after the design phase"). Where an older rule below says otherwise, it
  is marked "Superseded" and this section wins once built; until then
  the code follows the old rule.
- Gaps and edges:
  - Outer gap 13 px, inner gap 8 px, everywhere: tiling, snap zones and
    maximize. Fullscreen has no gaps.
  - No corner rule and no screen-edge border rule: every corner is
    rounded and every edge has the hairline border.
  - Superseded (owner, 2026-12-23, "The redesigns 76, 78, 80 and 81"): the dock's zone is
    13 + 81 = 94 px and windows start 107 px from that edge.
  - The dock's zone is 13 + 97 = 110 px for a dock at the bottom, left or
    right; windows start 123 px from that screen edge (zone plus outer
    gap). At other `dock.icon_size` values the zone is the icon
    + 55; with `dock.autohide` on the dock reserves none: it slides across its
    edge only (drawn by sash-wm), a 1 px edge strip brings it back, and it never
    comes over a fullscreen window (owner, 2026-12-16), except while the
    launcher is open on that monitor: then that monitor's dock (with its
    blur) is drawn and hit above the fullscreen window, below the overlay
    layer, without ending fullscreen or laying anything out again; never
    while locked (owner, 2026-12-20).
  - Unfocused windows are dimmed: 14% in the dark theme, 4% in the light
    theme.
- Two new settings on the closed list (see "Settings and
  configuration"): dock position (bottom, left, right; per monitor) and
  focus follows cursor (default on).
- Focus follows the cursor, sloppy (when the setting is on):
  - The pointer over a gap, the wallpaper or the dock keeps the current
    focus.
  - Focus changes only on real pointer motion: window geometry changing
    under a still pointer never changes focus; no pointer warp (superseded
    for mod+arrows, owner 2026-12-20: see "M19a"); a keyboard focus move
    stays until the pointer enters a different window.
  - Popups, the launcher, the lock screen and move/resize grabs keep
    focus.
  - The same rule across monitors.
- New tiled windows open at the pointer, on the monitor under the
  pointer:
  - The diagonals of the tile under the pointer choose the side (top,
    bottom, left, right); a centre zone (23.6% each way) splits the
    longer side. The split is 50:50.
  - Minimum tile 233 x 144 px: if a split would go below it, the other
    axis is tried, else the window floats.
  - Floating windows are not targets (the tile beneath is used). The
    pointer in a gap uses the nearest tile; over the dock or outside the
    usable area, the focused tile; a pointer that never moved, the
    focused tile.
  - The same rule for drag and drop.
  - Dialogs, windows with a parent and fixed-size windows keep the float
    rules (centred on the parent) and are never placed by this rule.
- Only windows the user started take the pointer placement and focus:
  started from the dock, the launcher or a keybind, through an
  xdg-activation token from sash-shell. Tokens are single use and expire
  after 34 s (a proposal, to confirm when built). Other windows open
  unfocused in the default spot and show needs-attention in the dock.
- Snapped windows in floating mode form a group: a tree of zones using
  the same rectangle code as tiling, so the gaps are identical by
  construction.
  - Dragging a shared edge moves the neighbours with the same gaps;
    adjacency comes from the zone tree, never from windows that happen
    to touch. Keyboard resize follows the same rule.
  - Resizing an outer edge, or moving the window, unsnaps it; an
    unsnapped window is no longer affected; the space it left stays
    empty and the neighbours stay as they are.
  - Minimum sizes and client minimum sizes stop the edge.
  - Floating windows that overlap the group are not part of it.
  - Groups are per workspace and monitor.
  - Snap zones are tree-compatible (halves, thirds, quarters), never
    freeform.
- Open questions (not decided; docs/plan.md has the proposals): GUI apps
  started from a terminal (no token); minimize in tiling and in snapped
  groups; raise on focus in floating mode; whether resize zones return
  on screen edges now that those edges keep their border.

## Gaps and geometry (M18a, owner)

- Outer gap 13 and inner gap 8, in logical pixels, everywhere: tiling,
  snap zones and maximize. Fullscreen: none. Each interior edge insets by
  4. The outer gap is applied on top of the usable area (after
  layer-shell exclusive zones), so a window sits 13 px from a panel.
- The corner rule and the no-border-on-screen-edge rule are removed:
  every tile and snapped window is a fully rounded rectangle with a
  hairline on all four edges.
- Window radius 13 (was 10).
- One function computes every visible rectangle from a cell, the usable
  area and the gap constants. Tiling, snap zones, the snap preview,
  maximize and drop targets all use it. Nothing else computes a gap.
- Gaps and radius are constants. Debug builds only:
  SASH_DEBUG_OUTER_GAP_PX, SASH_DEBUG_INNER_GAP_PX and
  SASH_DEBUG_RADIUS_PX override them; tools/check-release.sh proves them
  absent from release builds. SASH_DEBUG_GAP_PX is removed.
- Logical rectangles become physical pixels by rounding each edge on its
  own, so neighbours keep the exact gap at scales 1, 1.5 and 2.
- After M18a (owner): each gap is rounded to whole physical pixels once
  per scale (halves up: 13 at 1.5 is 20 on all four sides, 8 is 12), then
  the edges are placed; cell edges keep the per-edge rounding. Everything
  drawn inside a window is placed by that window's physical frame.
- Kept: the snap preview shows the visible rectangle; a drop or snap
  trigger over a gap belongs to the tile it borders; a tile floated from
  tiling starts from its visible rectangle; tile-all restores the exact
  tree. Colours do not change in M18a (the palette is M18c).
- Resize zones: unchanged in M18a (where they are is the open question in
  "Window manager requirements").
- Tests, standard checks, render time for 10 windows at 5120x1440 and
  3440x1440 (p50/p95/p99, no regression), a table of every constant
  changed; no tag; STOP and ask. M18b is not started.

## Theme, decorations and focus (M18b, owner)

- One theme module, the crate sash-theme: its values are exactly the
  tokens in docs/design.md, dark and light, selected by the appearance
  setting (automatic, light, dark). No colour literal anywhere else in
  sash-wm or sash-ui. A test compares every token with the spec's table
  (it reads docs/design.md) and fails if one differs. Until the settings
  protocol exists the appearance is a value in sash-wm's state; automatic
  has no source yet and means dark (known limit).
- Default accent teal (#5EC4BE dark, #0B6E6E light); blue (#0A84FF dark,
  #007AFF light) stays a preset. The accent never draws a window outline.
- Focus is shown by the bar tone (#15191C focused, #1B2024 not; light
  #E5E9EC, #EEF1F3), the outline (white 14% focused, 8% not; light black
  18%, 10%) and the inactive dim. Never a coloured outline.
- The inactive dim: black 14% (dark) or 4% (light) over the client area
  of an unfocused window (inside the outline, below it), never over its
  bar, never on a fullscreen window. It is one of the effect toggles on
  the closed settings list, default on; until the settings protocol
  exists it is a value in sash-wm's state (no environment variable).
- Server-side decorations: bar 34 px; buttons 34 x 34 in the order close,
  maximize, on the left (the M11b side); glyphs 15 px at a 2 px stroke,
  drawn by sash-wm from simple shapes (anti-aliased; sash-wm never
  depends on sash-ui or resvg); a hovered button shows a 21 px square of
  radius 5 behind its glyph (close #FF453A; the others the overlay at 12%:
  white dark, #1B2126 light); no hairline under the bar. The third slot
  (minimize, E5) is reserved: no glyph, no hover, no action of its own; it
  is bar (a drag moves the window, a press focuses and raises it, as on
  the rest of the bar), so the title does not move when E5 adds it.
  Superseded (owner, 2026-12-25): it is minimise ("One window bar").
- Glyphs and the title: the text token when the window is focused, the
  secondary token when not (white 92% / 62% dark; #1B2126 / #5A636A
  light). A hovered button's glyph is the text token in both states (the
  secondary token on the close square is 2.07:1 dark and 1.80:1 light,
  under 3:1; found by the contrast test, for the owner to confirm).
- The title is untrusted text (sash-text's client text): DM Sans 13 px,
  weight 500 focused and 400 not, centred in the width left after
  reserving 3 x 34 + 8 px on BOTH sides of the bar, cut with an ellipsis,
  laid out as one isolated run (an RTL or mixed title never reaches the
  buttons and never moves them; the full bidi algorithm is still a known
  limit), never in the debug recorder or logs.
- Window radius 13, the outline 1 px on all edges. No shadows (later).
- Snap preview: the accent at 12% fill with a 1 px accent edge at 60%,
  the same rounded shape and gaps as the window it previews.
- The old coloured focus border and the old palette are deleted, not
  hidden behind a flag.
- sash-ui takes its colours and focus-ring metrics from sash-theme (focus
  ring: 2 px accent, 3 px off the widget, docs/design.md). The derived
  tokens #006CDA, #006ADE and the 56% light secondary are removed with
  their floor test; the contrast tests use the spec tokens. Text on the
  accent fill is #0B1F1E (dark; owner, 2026-12-26) or #FFFFFF (light); the accent fill is the
  accent. Surfaces: page, raised and chrome (the spec's card is dark-only
  and unused). Hover is the overlay at 5%, pressed and selected 8%. There
  is no 35% level: a disabled control uses the secondary token plus a
  state shape.
- Contrast thresholds as before (text 4.5:1; glyphs and the focus ring
  3:1). A pair under its threshold is reported to the owner; a token is
  never changed to make a test pass.
- Tests: the token table against docs/design.md; contrast of every pair
  the spec uses; goldens at scales 1, 1.5 and 2, dark and light (focused,
  unfocused, hovered close, hovered maximize, maximized with the restore
  glyph, a tiled window with and without the dim); titles (long, empty,
  RTL, mixed script) never overlap the buttons and stay centred when
  short; hit-testing of both buttons, the reserved slot, the bar and the
  resize zones; mutation checks (the dim over the bar; swapped bar tones).
- Standard checks, render time for 10 windows with bars at 5120x1440 and
  3440x1440 with the dim on and off; a table of every constant and colour
  changed; no tag; STOP and ask. Minimize, shadows and M19 are not
  started.

## Spec alignment (M18c, owner)

- Interaction constants (docs/design.md, "Interaction constants"): resize
  zone 8 px inside the outline, corner zone 21 x 21, snap edge trigger 8,
  snap corner trigger 55, edge snap distance 13 (superseded, owner
  2026-12-13: edge snapping is removed), visibility rule 55,
  keyboard move/resize step 34, cascade 34. They supersede the older
  values in the sections below. Minimum tile 233 x 144 is defined as a
  constant and enforced from M19, not before. Cursor size stays open (21,
  24 or 34, decided in the hardware session). The tiled-resize floor of
  64 px per axis (M6) is not in the spec and is unchanged (listed for the
  owner).
- sash-ui metrics (docs/design.md): buttons 34 high, padding 13 (21 where
  the spec says), icons 15 (title bar), 21 (search, footer) and 24 (tray);
  radius min(shorter side x 0.236, 21) with the spec's hand-set exceptions
  (34 for the dock and the launcher panel).
- The SVG work budget is deterministic (nodes, path segments, layers,
  filter primitives of the converted tree); the wall clock is only a
  generous guard (owner, M18c).
- Confirmed by the owner (M18c): a hovered button's glyph is the text
  token; the outline is the token drawn over the bar tone, opaque.
  Automatic appearance means dark until a settings source exists.

## M19a, pointer focus (as built)

- Sloppy focus (setting on by default): one real motion that enters a window other than the focused one, from a window or a gap, focuses it; judged at the current geometry, so a window sliding under a still pointer never takes focus.
- Pointer focus never raises and never ends fullscreen; clicks raise.
- Blockers: move, resize and drag-and-drop grabs, a held button, a grabbed popup chain, a layer surface holding the keyboard, mod+Tab until release and the first real motion after it.
- The xdg activated state follows keyboard focus (set on the focused window, cleared on the rest).
- Pointer refresh: after every layout change, wl_pointer goes to the surface under a still pointer; it never moves keyboard focus.
- Typing guard (interim until E5): a window mapping within 377 ms of a keystroke delivered to a client maps unfocused. Keybinds and modifier keys alone are not typing. Only a keybind that spawns a client exempts the first window to map within 13 s; a keystroke typed before that map cancels it.
- Launches and the typing guard (owner, 2026-12-13): a window started with a valid activation token from the shell takes focus when it maps, whatever was typed before or after; windows with no token keep the guard. Only key presses are typing (a release is not). Settings started through the shell (sash-wm spawns it, no token) is exempt like a spawning keybind.
- Details, measurements and targets: docs/plan.md (M19a).
- The pointer follows focus moves (owner, 2026-12-20; superseding "no pointer warp"): when
  mod+arrows (the tiled focus move, also across monitors) or mod+Ctrl+arrows give the
  keyboard to another window, the pointer goes to the centre of that window's visible
  rectangle (the part inside the usable area). It is no real motion: focus follows the
  cursor never acts on it; the client under it gets enter and motion as with the pointer
  refresh. Not when the focus did not change, while a pointer lock or confinement holds
  the pointer, during a grab, or while locked. DRM moves the cursor; nested only sash-wm's
  pointer moves, not the host's cursor (known limit). Alt+Tab, mod+1..9 and closing a
  window leave the pointer. Details: docs/plan.md ("The pointer follows focus moves").

## M19b, placement at the pointer (owner)

- A new tiled window splits the tile under the pointer. `drop_side` on the tile's visible rectangle: the diagonals pick left, right, top or bottom; a centred 23.6% x 23.6% box picks centre; exact diagonal ties go to top or bottom. 50:50; left and top put the new window first, right and bottom second; centre splits the longer side, new window second.
- Fall-backs: pointer never moved, over a layer surface above the windows, or outside the usable area: the focused tile (else the most recently focused tiled window); in a gap: the cell containing it. Floating windows are never targets; dialogs, parented and fixed-size windows keep the float rules.
- Minimum tile 233 x 144 on the visible rectangle. A split that does not fit tries the other axis, else the new window floats. Dividers stop at the minimum or the client's minimum; the M6 64 px floor is removed. A client that raises its minimum after mapping stays tiled and clipped (known limit).
- A shrinking usable area floats the newest tiles until the rest fit (never closed); they return newest-floated first when there is room, only if untouched while floating.
- Confirmed (owner, after M19b): client minimums are not part of the shrink check; a window that floated at insertion does not return by itself (mod+F tiles it); recordings without the placement field replay with rule A, in test builds only.
- Details: docs/plan.md (M19b rules).

## M19c, dropping a dragged tile (owner)

- In the tiled default mode, a move that starts on a tile (mod+drag or a client move) floats it on press as before; on release it is tiled again at the pointer by the M19b rules (cell, `drop_side`, 50:50, the minimum with the other axis). A release inside its own visible rectangle at the press restores its leaf exactly. No room: it stays floating where dropped.
- Snap zones win. Shift at release floats instead; mod+F during the drag switches between tile and float at release (never tiles mid-drag).
  Superseded (owner, 2026-12-19): snap zones and Shift no longer apply to a dragged
  tile; it always ends tiled ("Dwindle tiling").
- While a release would tile, the snap preview shows the visible rectangle it would get (same code as the release); none with Shift, float at release, or no room.
- Floating windows and resizes are unchanged. Details: docs/plan.md (M19c rules).
  Superseded (owner, 2026-12-16): the floating default mode drops a dragged tile too
  ("Moving tiles").

## Moving tiles (owner, 2026-12-16)

- A dragged tile drops at the pointer (M19c) in either default mode; the default mode
  only decides how new windows start.
- mod+F on a floating window the user moved since it floated (a mouse move with
  motion, or a keyboard move) tiles it at its centre by the drop rules (cell, zone,
  50:50, the minimum with the other axis); if it does not fit there it returns to its
  leaf. A window not moved still returns to its leaf; tile-all is unchanged (lossless).
- mod+Shift+arrows move the focused tile one place that way: of every place it could
  take by splitting another tile 50:50 along that axis (side by side for left and
  right, stacked for up and down; before or after that tile), with the window first
  taken out of its leaf, the one whose centre moves the least that way (more than zero)
  wins; ties: the smallest move across, then the most recently focused tile. Places
  where a tile would go under the minimum are skipped; nothing happens if none is left
  (never floats). Focus stays on it. There is no swap any more.
- Details: docs/plan.md ("Moving tiles").
- A window whose leaf cannot hold it (under the minimum tile or its client's minimum)
  is tiled by the drop rules instead (at its centre, else splitting the largest tile):
  always with mod+F, with tile-all only for apps whose own minimum is above the minimum
  tile; elsewhere tile-all stays lossless (owner, 2026-12-18: windows opened late in the
  floating default mode got leaves too small to tile).

## Dwindle tiling (owner, 2026-12-19)

- docs/tiling-investigation.md accepted as recommended (R1 to R7, Q1 to Q12); the owner's
  Hyprland is the default config (dwindle, preserve_split). This section supersedes the
  rules listed at its end wherever they disagree.
- New tiled windows split the focused tile (else the tile under the pointer, the nearest
  cell in a gap, else the most recently focused tile). The axis follows the tile's shape
  (w >= h side by side), 50:50. The new window goes first only when the pointer is inside
  that tile, in its left or top half; else second. No minimum tile at insertion and
  nothing floats for room (no shrink rule); the minimum (233 x 144 or the client's) stops
  only dividers the user moves.
- mod+Shift+arrows (Hyprland's movewindow): swap with the single tile across the window's
  split; otherwise move into the tile 1 px past its edge by the insertion rule; nothing at
  the usable area's edge; never floats; focus stays.
- mod+arrows from a tile reach tiles only (the one touching that edge, most recently
  focused, then topmost or leftmost) and wrap at the usable area's edge to the far tiles
  sharing length. From a floating window the geometric pick stays.
- A dropped tile tiles by the insertion rule at the pointer (snap zones, Shift, mod+F
  during a drag and the own-rectangle rule kept).
- mod+F: an unmoved window returns to its leaf unless the leaf is under its client's
  minimum; a moved one tiles at its centre by the insertion rule. Tile-all is always
  lossless.
- Resizing tiles: keys move the right or bottom divider, or the left or top one at the
  boundary (meaning kept); mod+right-drag on a tile uses the press's quadrant and a
  boundary edge pulls the opposite divider; the window's other divider inside the pulled
  split is held.
- mod+J (togglesplit, approved) turns the focused tile's split the other way.
- Replays of m19b/m19c bundles keep the M19b placement in test builds.
- Dragged tiles stay tiled (owner, 2026-12-19; superseding "snap zones, Shift ... kept"
  above for tiles): a tile moved with the mouse always ends tiled: over a tile's cell (a
  gap counts) by the insertion rule; anywhere else (over the dock or a layer surface,
  outside the usable area) back in its own leaf. Snap zones and Shift do not apply to a
  dragged tile; only mod+F, during the drag or later, floats it. While a tile is dragged,
  snap, move, resize, minimize, move-tile, togglesplit, float all and tile all do nothing
  to it. The preview always shows the result. Floating windows' drags are unchanged.
  New bundles record `"drop_rule": "sticky"`; older ones replay the old drop in test
  builds. Details: docs/plan.md ("Layout switch sets the default; dragged tiles stay
  tiled").
- A lifted tile (a mouse move of a tile that will end tiled) has no bar and its client gets
  no configure while dragged; only a really floating window has a bar. mod+F during the
  drag gives the bar at the release (owner, 2026-12-19).
- Superseded by this section: "Window manager requirements" new-windows-at-the-pointer
  bullets; M18c "minimum tile enforced from M19"; "M19b, placement at the pointer" (all
  but dividers stopping at the minimum); M19c "by the M19b rules" and "No room: it stays
  floating"; "Moving tiles" mod+F wording, the mod+Shift+arrows least-centre paragraph and
  the 2026-12-18 tile-all clause; the session-lock mod+Shift+arrows sentence; M3's
  new-window rule, "No wrap-around" and the rule A bullets (old replays only); M4's
  directional focus over every window (now only from a floating window); the 3 x 3 grid
  for tiled windows (M4, M11b; floating windows keep it); M6 "Edges on the output
  boundary do nothing" and "an edge cell moves that edge's split". Details: docs/plan.md
  ("Tiling like Hyprland (owner, 2026-12-19), as built").

## Animations (owner, 2026-12-10)

- docs/animation-investigation.md accepted as proposed; durations and the
  curve are in docs/design.md ("Motion").
- Logical state never waits: layout, focus, hit-testing and configures
  change at once; only what is drawn follows. Hit-testing uses the final
  rectangles during an animation (known behaviour).
- Pointer-driven changes (drags, interactive resizes, tiled split drags)
  are never animated; the release animates from where the window was.
- Interruptible: a change during an animation starts from the drawn value.
- Idle is 0 frames: frames are requested only while something animates.
- A window changing size draws its newest buffer scaled to the drawn
  rectangle (option A); the frame (outline, bar, dim, rounded mask) is
  drawn at the drawn rectangle by the same shape code.
- Fullscreen is never animated (entering and leaving jump).
- "Animations" is an effect toggle on the closed settings list (key
  effects.animations, default on). Off draws every change at its end at
  once. Tests run with it off unless a test turns it on.
- Minimize animates towards the dock icon; the shell reports icon
  rectangles through a new sash_shell_v1 request (approved, step 5).
- Steps 1 to 5 of the report, a report and a STOP after each.
- Superseded in part (owner, 2026-12-12): rearranging dock tiles glides.
  The held tile follows the pointer (drawn above the others), the others
  glide out of its way and it glides into its place when let go; the
  menu's Move left and Move right glide too (233 ms, the design's curve).
  Only the drawing moves; the order is final at once. Windows keep the
  rule that pointer-driven changes are never animated.

## Panels from the mockups (owner, 2026-12-12)

- The launcher, the dock, the dock's calendar and quick settings popovers
  and the Settings app match the mockups 08, 09, 11, 12 and 13; their
  values are in docs/design.md ("PANELS"). The other apps in the mockups
  (music, browser, calendar, files) are not built.
- Glass: the mockups' glass (tint 82%, blur 55, saturation 110%) replaces
  Glass B. sash-wm draws real background blur behind the surfaces that ask
  for it (first-party only), measured for frame time.
- Quick settings: built to the mockup. Dark mode, Keep awake and Do not
  disturb work at once; Wi-Fi, Bluetooth, volume, the microphone and
  brightness are drawn but shown as unavailable until a D-Bus
  investigation (crates, licences) is reported and approved. No media
  card.
- Recent files (superseding in part "Recents" under M17): the launcher
  shows the last four entries of the standard recent-files list
  (~/.local/share/recently-used.xbel, written by apps), opened with
  their default app. File names are untrusted text, never logged or
  recorded.
- Settings has every page and option in the mockup. The closed settings
  list gains: the glass effect (an effect toggle), blur strength, icon
  theme and interface font. Pages that need D-Bus show as unavailable
  until it is approved.

## Wallpapers and D-Bus (owner, 2026-12-12)

- JPEG wallpapers through zune-jpeg (and zune-core), in sash-ui's
  wallpaper loader only: decoded in the shell and Settings, never in
  sash-wm (whose wallpaper value accepts .png, .jpg, .jpeg and .svg in any
  case and never opens the file).
- Superseded (owner, 2026-12-18): Settings' wallpaper section has "Add pictures",
  which opens the file dialog (the FileChooser portal on the session bus, pictures
  only, several at once). The pictures picked stay in the row, newest first, until
  removed (Remove with Undo), in a 0600 file under ~/.local/state/sash/ (at most 34,
  paths of at most 4096 bytes; a missing file is hidden). The row shows the default,
  the wallpaper in use, the picks and at most 10 of the system's; with no bus or
  portal, Add says why. Paths are client text. The Lock screen and Users pickers
  still list the pictures in ~/Pictures and ~/Downloads (newest first), then the
  system's. sash-settings depends on zbus directly for this (no new crate).
- D-Bus (docs/dbus-investigation.md; the owner left the choices to
  Claude): zbus 5.19 (the stack AccessKit uses), default features off,
  `async-io` and `blocking-api`. Only sash-shell and sash-settings connect,
  each on a D-Bus thread feeding calloop; sash-wm never does. The shared
  code is a module of sash-shell's library (no new crate). Volume and the
  microphone go through /usr/bin/wpctl (no crate). New Wi-Fi networks are
  saved for the user only (no polkit agent). Text from D-Bus (SSIDs,
  device names, notifications) is client text, never logged or recorded.
- Order: B1 (the plumbing, volume, microphone, brightness, the Sound
  page), then Wi-Fi, Bluetooth, notifications (its own investigation
  first); a report and a STOP after each.

## Notifications (owner, 2026-12-12)

- docs/notifications-investigation.md accepted as proposed. sash-shell is the
  session's notification server (org.freedesktop.Notifications, spec 1.3) on
  the session bus, through zbus (no new crate). It asks for the name without
  replacing another owner; when another program holds it, Settings says so.
- Steps: B4a (the server, banners, Do not disturb, the Settings page), then
  B4b (the list, a section of the calendar popover); a report and a STOP after
  each.
- Untrusted: summary, body, app name and action labels are client text, never
  logged, recorded or written to disk; no markup is parsed (the text shows as
  sent); icons are theme names (the existing lookup) or checked image-data
  (at most 1024 x 1024), never file paths or URIs.
- Constants: a banner stays 5 s (expire -1; 0 and critical never expire), at
  most 3 shown, 89 kept, 13 per second per sender, 3 actions. Banners at the
  top right of the usable area, whatever side the dock is on. Do not disturb
  stays shell state (resets at login) and shows critical banners only.
- The body has at most two lines (a greedy wrap in sash-text).
- A click sends ActivationToken (a token from the shell) before ActionInvoked.
- Tests never reach the owner's session bus: the server is set only in
  sash-shell's main, and every test that starts the real shell points it at a
  bus that does not exist. (A nested run on the host would serve the host's
  session bus: open, for the owner.)
- The .deb depends on dbus-user-session.
- Confirmed by the owner (after B4a): the section as written, and the
  differences from the investigation as built (the name taken without
  replacing another owner; one top-layer surface per banner; no animation; an
  "Open" button for the default action; no Do not disturb switch in Settings;
  Settings checks the session bus; signals only to the sender; image-data kept
  at most 89 x 89). The test VM guest gets dbus-user-session and libnotify-bin
  (apt in the guest).

## Notifications redesign (owner, 2026-12-20; mockup 58)

- docs/notifications-redesign-investigation.md, the owner's answers as proposed; values in
  docs/design.md ("NOTIFICATIONS (mockup 58)"; the light values stay PROPOSAL). It
  supersedes the conflicting lines of "Notifications (owner, 2026-12-12)": no markup, 3
  actions, two body lines, image-data kept at 89, no animation, the fixed 5 s.
- Toasts: DM Sans; one top-layer surface per toast, the card inside its shadow's room;
  only the card (and an open More menu) takes the pointer (an input region). The title in
  at most 2 lines, the body 3 (8 when opened with Show all); up to 3 buttons, the third
  More with a menu, 8 actions in all; Close always shown (the time left of it); both a
  click on the card and the Open button are the default action; pictures kept up to 144.
  An app's own expire time is clamped to 2 to 30 s (default 5 s); no duration setting.
  21 from the top and right of the main display's usable area, 13 apart, 3 at most (a
  pile counts once; a fourth sends the oldest to the list); the others slide 233 ms
  (margins of each surface: no protocol change). A focused full-screen window holds the
  toasts; critical ones show over it on the overlay layer.
- Markup (body-markup): `<b>`, `<i>`, `<u>` drawn; `<a>` keeps its text only and no link
  is ever opened; entities decoded; anything else shows as sent. The parser (sash-text's
  StyledText) is strict, capped (8192 bytes looked at, depth 16) and never panics.
  image-path and sound-file stay refused.
- Inline reply (KDE's inline-reply, NotificationReplied to the sender only): the toast
  takes the keyboard (exclusive) only while its field shows; reply text is the user's,
  never logged. Progress bars (`value`, an action keyed `cancel`; no countdown, 89 s
  without an update sends it to the list). Piles on the screen and piles and groups in the
  list. The Do not disturb summary when it ends. The list stays in the calendar popover,
  critical first, scrolling past 377.
- Sounds: `notifications.sounds` (on, off; default on), on the closed list and in Settings
  > Notifications. A freedesktop theme name (`sound-name`, else by category or urgency)
  from /usr/share/sounds/freedesktop/stereo only, played by /usr/bin/pw-play, one at a
  time; never for low urgency, `suppress-sound` or during Do not disturb; silent when the
  file or pw-play is missing. Arch ships the theme as sound-theme-freedesktop; trixie's
  package is sound-theme-freedesktop (for the .deb's Recommends when packaging resumes).
- Now playing (MPRIS): a toast for a new track while a player plays (5 s, never listed,
  changed in place); none while its window has the keyboard, during Do not disturb, while
  held or locked, or when its app rule is not toasts; the player's own toast for that
  track is dropped. New system senders (Bluetooth, battery, copy jobs) are later work.
- Details and known limits: docs/plan.md ("Notifications redesign, as built").

## The tray (owner, 2026-12-13)

- docs/tray-investigation.md accepted with these answers: build it with the caps;
  the chevron only when there are more than 3 icons (option b); Passive items hidden
  in the capsule and listed under the chevron; Activate gets an xdg-activation token
  first (ProvideXdgActivationToken) where the item has it, else the window opens
  unfocused; menus in the existing menu style, a submenu replacing the rows with a
  Back row, no mnemonics, no shortcuts shown; the VM guest gets python3-gi and
  gir1.2-ayatanaappindicator3-0.1 (apt in the guest).
- Confirmed by the owner (after T1): the chevron also when only Passive items are
  left out of the capsule; both watcher names (org.kde and org.freedesktop, asked
  for without replacing another owner); the limits in the investigation;
  IconThemePath never read.
- Titles and menu labels are client text, never logged or recorded. Steps T1 and T2,
  a report and a STOP after each; tests never reach the owner's session bus.
- The tray popup (owner, 2026-12-22, mockup 60; docs/design.md "TRAY POPUP"), superseding
  the chevron's text list, "only when there are more than 3 icons" and the hiding of
  Passive items: the user chooses which icons are in the dock (at most five; a new app goes
  there while fewer than three are) and which in the popup behind the arrow, by dragging
  or the icon's menu. An item asking for attention steps in beside the arrow until it
  stops. A middle click, the wheel and ContextMenu are passed to the app. Places are kept
  as keyed hashes in `~/.local/state/sash/tray` (0600), never names. Details:
  docs/plan.md ("The tray popup").
- Rearranging tray icons glides like the dock's tiles (233 ms), in the dock and in the
  popup; only the drawing moves, the order is final at once; at once with Animations off
  (owner, 2026-12-22).

## Files (owner, 2026-12-13)

- docs/files-investigation.md, with the owner's answers. The crate and binary
  sash-files, shown as "Files", to the mockup 15 (values in docs/design.md).
- Started by sash-wm like Settings (owner, after the answers): /usr/bin/sash-files on
  the fixed list, with its own privileged role that may only read the settings and
  ask for blur (never change a setting, never layer-shell or the window list). The
  shell asks sash-wm to start it (a request with no path or string); several windows (owner, 2026-12-16: every app but Settings). Started any other way it is an ordinary client: the default dark
  theme, no blur. Apps it opens are ordinary clients.
- The top row: Sash's server-side bar as for Settings (option A); the tabs and
  toolbar inside the window.
- Opening a file: Files asks for an xdg-activation token with the click or key that
  opened it and gives it to the app (the focused-client rule sash-wm has).
- Drives: Files may use D-Bus for UDisks2 (other drives, mounting, eject), through
  the same zbus; text from it is client text.
- What Files remembers (grid or list, density, the details pane, the sort) is kept in
  a file of mode 0600 under ~/.local/state/sash/, never folder contents or names.
- Favourites (owner, 2026-12-17): the sidebar's Favourites are the shared GTK bookmarks
  file ($XDG_CONFIG_HOME/gtk-3.0/bookmarks), so other apps' file dialogs show the same
  folders. Home stays first and fixed; with no file, Documents, Downloads and Pictures
  show and the first change writes them. Only local file:// folders show; every other
  line is kept as it is. Add (a folder's menu, or a drop between rows), remove (with
  Undo), reorder (drag, the menu's Move up and Move down, Alt+Up and Alt+Down). Written
  atomically keeping the file's mode (new: 0600, its folder 0700); a link is never
  replaced; read with caps (64 KiB, 4096 lines, 34 shown). Paths and labels are client
  text, never logged or recorded; Files' own state file still holds no folder names.
- .desktop parsing, the default-app rules and launching move from sash-shell into
  sash-ui (no new crate).
- Opening a folder in Files (owner, 2026-12-16): Files offers itself for folders in
  Settings > Apps; when it is the folder's default, the shell sends the folder through
  sash-wm (`sash_files_v1`, version 1, like the Text Editor's open: only the shell may
  send; sash-wm checks only an absolute path of bounded length, starts Files if
  needed, and never opens, logs or records it) and Files goes there. The path bar can
  be typed in (a click on it or Ctrl+L; `~` and absolute paths).
- File names and paths are untrusted text (client text): never logged or recorded.
- Steps F1 (browsing), F2 (file operations, Trash with Undo, drag and drop), F3 (tabs
  and drives); a report and a STOP after each.

## File dialog (owner, 2026-12-17)

- docs/file-chooser-investigation.md, the owner's answers all as recommended. sash-shell
  serves org.freedesktop.impl.portal.FileChooser (the Access pattern); the dialog is
  /usr/bin/sash-files --file-chooser, started by sash-wm in its own FileChooser role
  (read the settings, ask for blur; no sash_files_v1, no relays, not counted in Files'
  16 windows) through the shell-only `start_file_chooser(fd, x11_parent)` request
  (sash_shell_v1 version 19). sash-wm hands the socket on unread; the shell and the
  dialog talk over it in a capped format. At most 8 dialogs; none while locked.
- The dialog is a modal child of the asking window (an imported xdg-foreign handle, or
  an X11 window); a dialog-role window always floats, centred when it has no parent. It
  takes focus with a token the shell asks for only when the asking app's window is
  focused.
- Only local file:// URIs of what the user chose are returned; `writable` is never
  sent; paths, names, filters, choices and app ids are client text, never logged or
  recorded. Recent only while privacy.recent_files is on; the dialog writes no recent
  entry. Hidden files: a toggle in the dialog, off each time. Mounted drives only (no
  UDisks2 in the dialog role). SaveFiles name clashes get unique names without asking;
  "Replace <name>?" is the only confirmation.
- Steps C1 (plumbing and a minimal Open), C2 (Open in full) and C3 (Save and SaveFiles)
  are built (owner, 2026-12-18: C2 straight on to C3). FileChooser is in sash.portal and
  sash-portals.conf (`sash;gtk`).
- C3 as built: Save has a name field with the name less its extension selected;
  "Replace <name>?" is the only question; an existing folder's name is refused. SaveFiles
  shows folders only; a taken name becomes "name (2).ext" without asking. New folder in
  Save, SaveFiles and folder mode. The dialog never creates or writes the chosen file.
- An X11 parent (owner, 2026-12-18) is kept only when that X11 window is the focused
  toplevel when start_file_chooser arrives (the window with the keyboard, else the
  layout's focused window); otherwise the dialog has no parent and opens centred.

## Show in folder (owner, 2026-12-18)

- sash-shell serves org.freedesktop.FileManager1 (only when sash-wm runs the session),
  asking for the name without replacing another owner (queued behind it). Only file://
  local paths, capped. ShowFolders opens the folder; ShowItems and ShowItemProperties
  open the item's folder with it selected. Routed by the inode/directory default: Files
  (also with no default) through sash_files_v1, else that app with the folder and the
  startup id as its activation token. URIs and tokens are client text.

## Software (owner, 2026-12-14)

- docs/app-store-investigation.md, with the owner's answers. The crate and binary
  sash-software, shown as "Software", to mockup 16 (values in docs/design.md).
- Started by sash-wm like Files: /usr/bin/sash-software on the fixed list, with the
  same small role as Files (read the settings, ask for blur); several windows; the shell
  asks sash-wm to start it. Sash's server-side bar (option A); the search, Updates and
  the sidebar inside the window.
- Flatpak is always supported: installs go to the user's installation (`--user`: no
  polkit, nothing system-wide changes); the store makes sure the user has the Flathub
  remote (added for the user when it is missing). The `flatpak` CLI by absolute path
  (/usr/bin/flatpak) on a worker thread; no libflatpak.
- Superseded (owner, 2026-12-14, docs/software-online-investigation.md): Software may
  use the network when it enhances the experience, provided all of it can be turned
  off completely in Settings. Built that way: star ratings and written reviews (read
  only) from odrs.gnome.org, screenshots from dl.flathub.org only (other hosts
  skipped). One setting, `software.online` (on by default), on the closed list and in
  Settings > Privacy: off, nothing is fetched or shown and the cache is deleted. HTTP
  through the crates ureq and rustls; JSON through serde_json (approved). No account,
  no writing reviews. Discover is still filled from the local AppStream catalogue.
- The catalogue (AppStream XML, gzip) is untrusted: parsed with roxmltree and flate2
  (approved as direct dependencies), with size and node caps. Everything in a listing
  is client text: never logged or recorded; markup shown as plain text; links never
  followed by themselves. The store never adds other remotes, bundles or untrusted
  packages.
- An install, update or removal keeps running when the window closes (the worker
  finishes it, then the process exits).
- Flatpak apps in the shell (owner left it to Claude, 2026-12-14): the icon loader
  may also read icons from Flatpak's exported icon trees (the root-owned
  /var/lib/flatpak/exports/share/icons, and the user's own
  ~/.local/share/flatpak/exports/share/icons, owned by the user) and the catalogue's
  icons; .desktop files are also found in both exports/share/applications
  directories. The existing SVG and PNG caps apply.
- System installations and PackageKit (system packages) are later, each its own
  question.
- Redesigned (owner, 2026-12-22; designs 62, 64 and 65, replacing mockup 16; docs/design.md
  "SOFTWARE"). Kept: Sash's bar, no account, no writing reviews, the flatpak worker. An app's
  own catalogue colour is data (`sash_theme::on_brand` picks readable text on it). While
  `software.online` is on, Flathub's app of the day is asked for once a day (flathub.org,
  kept and deleted with the ratings); else the newest release is shown big. Free space is
  checked before a download (/usr/bin/df). Details: docs/plan.md ("Software's new look").
- Pin to the dock, download finished, automatic updates (owner, 2026-12-23): Software names
  an app to the shell through sash-wm (`dock.pin`, `software.finished`: Software only, a
  checked app id, relayed to the shell only, never stored or logged). An install that ends
  after the window closed gets a notification with Open. "Update apps by themselves"
  (`software.auto_update`, off by default): once a day, on Wi-Fi or a cable that is not
  metered and with no Software window open, the shell starts
  `/usr/bin/sash-software --update-closed`, which updates only apps that are not running.
  An update asking for more access is accepted (known limit). Details: docs/plan.md.
- Software's and Settings' icons are the owner's store.svg and settings.svg (2026-12-23).
- Steps W1 (the catalogue, Discover, categories, search, the app page, install and
  remove with progress, Installed, Updates), W2 (Flatpak apps in the launcher and
  dock: .desktop files and icons); a report and a STOP after each.

## One window bar (owner, 2026-12-25; design 89)

- Every window has Sash's bar, 34 px: close, maximise and minimise at the left, drawn and
  handled by sash-wm, so an app that hangs can still be closed. Sash's own apps fill the rest
  of it with their tabs, path, search and tools (`sash_window_bar_v1`, only for apps sash-wm
  started itself; not the shell or the file dialog); 55 px always stay free to drag. What a
  design does not show, or does not fit, goes behind the three dots.
- A double click maximises or restores; a right click or mod+W opens the window menu
  (minimise, maximise, keep on top, move to workspace, close), drawn by the shell. Keep on top
  is for floating windows and the session only.
- A tile has no bar and no buttons; an app that fills its bar keeps its own row there.
- It supersedes M18b's reserved third slot, M11b's "No minimize, no menu, no double-click
  action", M4's ignored show_window_menu and the rows under the bar in Sash's own apps.
  Live previews show Sash's own apps with their bar.
- Details: docs/design.md ("WINDOW BAR"), docs/plan.md ("One window bar for every app").

## Files redesigned (owner, 2026-12-25; designs 87, 88 and 93)

- Replaces mockup 15; docs/design.md ("FILES", "FILES' TABS"). The file dialog keeps the
  older look. A folder another app opens is a new tab in the Files window on the workspace
  shown, else a new window (`sash_files_v1` version 2; `open_window`, from Files only); a
  dialog is never that window. View and sorting are remembered per folder as keyed hashes.
  "Open with" opens once; Properties changes the default app, and permissions of your own
  files only.
- "New tab" (the plus) is always in the bar, not in the file dialog (owner, 2026-12-26).
- Groups (owner, 2026-12-27; board 94): they follow the sorting (Name, Date, Size, Kind; search
  by folder, Trash by when deleted). "Show in groups" is on by default and remembered per folder,
  not on the closed settings list. No empty groups, no heading with only one; none in the file
  dialog. By date, folders stand among the files by their own date; in every other sorting they
  come first. Downloads starts as a list, newest first; a folder the user has set stays as set.
- The heading is sash-ui's `GroupHeading`: it stays at the top, is pushed by the next one and
  follows the glide. Ctrl+A and Select all take folded files too. Details: docs/plan.md ("Files:
  groups that follow the sorting").
- Archives: Compress makes .zip, .7z and .tar.xz, with a password (AES-256) for .zip and
  .7z; Extract opens those and .tar.gz, .tgz and .gz (owner, 2026-12-26; opened only). Crates
  zip, sevenz-rust2, tar, lzma-rust2 and flate2 (approved), no bzip2.
- An archive is untrusted: everything goes to a hidden 0700 folder beside the result first
  and is moved into place only when whole; absolute paths, "..", devices and links that leave
  the folder never come out; caps on entries, depth and memory, and room stays free on the
  disk. Cancel, an error or a wrong password leaves nothing behind and the archive as it was.
  Archive names and passwords are never logged. Details: docs/plan.md ("Files: archives").
- Nothing Sash reads from a folder a user or others can write to may wait for a named pipe:
  every such open goes through `sash_ui::plain` (sash-wm has its own `plain.rs`; Gallery and
  the Text Editor have theirs), each with a test that has a deadline.

## Terminal (owner, 2026-12-26; design 91)

- docs/terminal-investigation.md, the owner's answers as recommended. The crate and binary
  sash-terminal, shown as "Terminal". Started by sash-wm like the Calculator (fixed list,
  Files' small role; sash_shell_v1 version 30), several windows. The engine is
  `alacritty_terminal` 0.26.0 (approved with its crates) behind Sash's own guards; the
  pseudoterminal and the drawing are Sash's own.
- Super+Enter opens it; the backup terminal (foot) when it is missing, fails or shows no
  window in 5 s (PROPOSAL). sash-wm does this alone, also while the shell is dead.
- What is printed is untrusted. Nothing printed, typed, pasted, titled or pathed is logged or
  recorded; a program never reads the clipboard; the shell inherits no Sash descriptor.
  Password and administrator come from the kernel, never from what is printed.
- Its icon is the owner's terminal.svg (2026-12-26).
- In a tile its row is always there, with one tab too: the title, the plus and the three dots
  at the floating bar's places (owner, 2026-12-26, superseding design 91's slim row only for
  some states). Nothing that comes or goes in it moves the text.
- Tabs (at most 34, PROPOSAL): the plus is always there. A new tab starts in the shown shell's
  folder; closing asks only while a program runs and names it by the kernel's name, never its
  arguments. Tabs behind are read in turns, 1 ms together, and never drawn.
- Search is Sash's own (the engine's can run without end). Searches are never logged and go
  with the tab.
- Links and paths react only with Ctrl held and open only on a click or Ctrl+Enter in the
  search: http and https in the browser, existing local paths by type; never programs,
  installers, .desktop files, pipes, devices or other kinds of link. While `ssh` is in front
  only web links open. `sash_text_editor_v1` version 2 has `open_at` (path, line, column),
  checked like `open`; the Terminal may send only that and `sash_files_v1`'s `open`.
- "It finished" says the time and whether it worked, never what was printed.
- Its settings stay with the app, outside the closed list. The drop-down terminal is Super
  and the key above Tab.
- Tests run a fixed shell in a scratch folder, never the owner's.
- Steps, a stop and the owner's try after each: 1 one window (built), 2 tabs, search and
  links (built), 3 the shell script and finished notices, 4 splits and settings, 5 tabs dragged out
  and the drop-down, 6 the screen reader. Details: docs/plan.md ("Terminal").

## Smooth scrolling (owner, 2026-12-26)

- In Sash's own apps a wheel notch, a page key and keyboard focus glide to their place in
  144 ms; notches add up, turning starts from what is drawn. Fingers, fine wheels and a
  dragged scroll bar are followed directly. One shared piece, `sash_ui::scroll`; no app has
  its own.
- Logic is at the target at once; only the drawing follows, by whole physical pixels. A
  press hits what is seen and stops the glide there. 0 frames at rest.
- `pointer.smooth_scrolling` (on by default), under Scroll speed; nothing glides with
  Animations off. sash-wm sends every client the same wheel events as before.
- Lists show a cut row at their lower edge. The Terminal rests on whole lines. Files and its
  dialog scroll by pixels like a page, 55 a notch (PROPOSAL), and may rest with a row cut at
  both edges; in Files, rows and thumbnails are put in place without rebuilding the window, and
  thumbnails are made ahead on three threads, visible ones first. Details: docs/plan.md
  ("Files scrolls like the others").
- Known limit: a window over the whole 5120 x 1440 does not make every frame at 240 Hz in
  Files, Gallery, the Text Editor and the Terminal. Details: docs/plan.md ("Smooth
  scrolling").

## Keep the desktop smooth (owner, 2026-12-23)

- `session.keep_smooth`, in Settings > Desktop and dock: apps run in `sashapps.slice` with
  MemoryHigh at the memory less a tenth (at most 3 GiB less), so a program that fills the
  memory slows down before the desktop does. Applied by the shell, only when sash-wm runs the
  session. It closes nothing: closing an app when memory is full is a later question.
- Known limits: Flatpak apps and background services are not covered; the gain is not
  measured. The load test (tools/measure/smooth.sh --run) runs only with the owner's yes.
  Details: docs/plan.md ("Keep the desktop smooth").

## Text Editor (owner, 2026-12-14)

- docs/text-editor-investigation.md, with the owner's answers. The crate and binary
  sash-text-editor, shown as "Text Editor", to the design 17 (values in
  docs/design.md).
- Started by sash-wm like Files (option b): /usr/bin/sash-text-editor on the fixed
  list, with Files' small role (read the settings, ask for blur); several windows. Opening
  a file goes through sash-wm: a privileged request carrying the file's path, sent only
  by the shell and Files; sash-wm relays it to the editor (starting it when it is not
  running) and never opens, logs or records the path. A text file opened any other way
  starts an ordinary copy (the default dark theme, no blur).
- The top row as the design has it: the editor draws its own window buttons and tabs
  in one 55 px row (the owner wants the other apps changed the same way later, not
  now). sash-wm still draws the outline, the rounding and the dim, and keeps its
  resize zones; it draws no bar for it. Superseded (owner, 2026-12-18): the editor uses
  Sash's server-side bar like Files (option A); its tabs and tools sit in one 47 px row
  under the bar; it draws no window buttons. Superseded (owner, 2026-12-25): they are in
  the window's bar ("One window bar").
- JetBrains Mono (SIL OFL 1.1) is bundled for the text, like DM Sans: the
  licence beside the font, listed in NOTICE.
- Unsaved changes when a window or tab closes: ask "Save changes?" (Save, Don't save,
  Cancel).
- Right-to-left paragraphs stay a known limit (no bidi algorithm yet).
- Files: UTF-8 text up to a size cap; others are not opened (a message says why).
  Contents and file names are the user's text: never logged or recorded. Saving is
  atomic and keeps the file's mode.
- Highlighting by Sash's own small highlighters (no crate).
- Steps X1 (one file per window: the text area, open and save, editing, the
  clipboard, undo, line numbers, highlighting, find and replace, the status bar,
  opening from Files and the launcher) and X2 (tabs, the folder sidebar and the
  outline, the minimap, the colour swatches, the menu); a report and a STOP after
  each.

## Quick settings to mockup 11c (owner, 2026-12-15)

- Quick settings matches the close-up mockup 11c (values in docs/design.md).
- Layout switch (Tiled, Floating): float all or tile all on the shell's monitor at
  once, through a new sash_shell_v1 request; sash-wm tells the shell which the
  monitor is in. The default mode stays in Settings (the shell does not change it).
  Superseded (owner, 2026-12-19): the Layout switch also sets the monitor's default mode
  (the existing setting, through the existing request; sash-wm writes and broadcasts it),
  so new windows open that way. The switch shows the default mode; Settings and the
  switch stay in sync both ways; a click on the shown choice applies it again. Float all
  and tile all by keybind leave the default.
  Superseded again (owner, 2026-12-19): the Layout switch is per workspace: float all or
  tile all on the shown workspace and that workspace's own mode (session only), never the
  setting; it shows the shown workspace's mode. The per-monitor default mode (Settings'
  "Default layout", renamed from "New windows open") is the mode new workspaces start in,
  the first one at boot included; a change reaches only later workspaces and the unused
  empty last one. Float all and tile all by keybind leave the workspace's mode.
- The volume arrow opens the apps playing sound: at most six rows, more scroll
  inside; a click on an app's icon mutes it.
- Superseded (owner, 2026-12-15): quick settings gets the Now playing card from the
  mockup, only while something plays or is paused (the lock screen's MPRIS code).

## Gallery (owner, 2026-12-15)

- The crate and binary sash-gallery, shown as "Gallery", to mockup 25 (library,
  viewer, video, edit); its icon is the owner's photos.svg. Started by sash-wm like
  Software (fixed list, Files' small role), several windows.
- Video through GStreamer with the gstreamer-rs crates (MIT/Apache; the GStreamer
  libraries are LGPL). Not mpv or FFmpeg (GPL in Debian).
- jpeg-encoder (saving edited copies) and kamadak-exif (camera details) approved.
- Editing saves a copy next to the original. File names, paths, pictures and EXIF
  are the user's data: never logged or recorded.
- Video plays (owner, 2026-12-20), as built: gstreamer, gstreamer-app and
  gstreamer-video 0.25 (default features off, no version feature: trixie's 1.26
  builds), one playbin per open video from a `file://` URI of the absolute path only
  (adaptive demuxers never plugged), frames to an appsink at the size
  shown (newest wins), autoaudiosink, the bus on a thread; the controls of mockup 25
  (play, seek, times, mute and volume, full screen) and the length on library tiles.
  GStreamer's log is off, its error texts never printed. Limits: no speed chip, no
  deinterlacing, software frames only. Details: docs/plan.md ("Gallery video, as built").
- Tracks, subtitles, thumbnails and details (owner, 2026-12-20), as built: an audio
  picker when a video has more than one audio track and a subtitle picker (Off, the
  video's own text streams, and .srt/.vtt/.ass/.ssa files next to it with its stem,
  local only, read with caps); off at first unless a stream's title says forced
  (PROPOSAL); choices kept per video for the session; cues drawn by Gallery over the
  frame. A frame about a tenth in is a video's thumbnail (the probe thread, the picture
  thumbnails' memory budget). The details pane has sections (File, Picture, Camera,
  Location, Video, Audio, Subtitles) and Show in Files (FileManager1 over zbus, already
  in the tree). Track titles, cue text and GPS are client text: never logged or
  recorded; GPS is text only, marked as personal data, never fetched as a map. Details:
  docs/plan.md ("Gallery tracks, subtitles, thumbnails and details").
- Videos open in Gallery (owner, 2026-12-20): a type matches its aliases
  (video/x-matroska is video/matroska); a video/* type with no default goes to Gallery;
  an explicit mimeapps choice of another player still wins. Files reads the app list
  again when it is over 5 s old. Details: docs/plan.md ("Videos open in Gallery").

## System monitor (owner, 2026-12-15)

- The crate and binary sash-system-monitor, shown as "System monitor", to mockups
  26, 27 and 28; its icon is the owner's system-monitor.svg. Started by sash-wm like
  Software (fixed list, Files' small role), several windows.
- Left out for now: "Everyone" (other users' processes; it needs polkit).
- Built: "Not responding" (sash-wm pings windows and tells the monitor which do not
  answer, a privileged path), graphics usage where the driver reports it (else
  "Unavailable"), the keybind that opens it from anywhere (chord proposed and
  checked for clashes).
- Ending, pausing and reprioritising only the user's own processes; ending what the
  desktop needs asks first (mockup 28). Process names and command lines are client
  text: never logged or recorded.

## Calculator (owner, 2026-12-15)

- The crate and binary sash-calculator, shown as "Calculator", to mockup 32 (basic,
  scientific, history, convert). Started by sash-wm like Gallery (fixed list, Files'
  small role), several windows; Sash's server-side bar (option A).
- Currency is online and can be turned off completely: the European Central Bank's
  daily euro reference rates, fetched at most once a day and cached. One setting,
  `calculator.online` (on by default), on the closed list and in Settings > Privacy;
  off, nothing is fetched or shown and the cache is deleted. Tests never reach the
  network.
- Expressions, results and the history are the user's data: never logged or
  recorded.

## Calendar (owner, 2026-12-23)

- The crate and binary sash-calendar, shown as "Calendar", to the designs 66 and 67
  (docs/design.md, "CALENDAR"); its icon is the owner's calendar.svg. Started by sash-wm
  like the Calculator (fixed list, Files' small role; `start_calendar`, sash_shell_v1
  version 26), several windows; Sash's server-side bar (option A).
- Step 1 (built): calendars on this computer, one iCalendar file each in
  `$XDG_DATA_HOME/sash/calendar` (0600, the folder 0700), written atomically off the main
  loop, read with caps; what Calendar does not know is written back unchanged; a damaged or
  too large file is never touched. Dates, repeats and time zones are Sash's own code (no
  crate).
- Every change can be undone, removing a calendar too; a change to a repeating event asks
  "Only this one" or "All of them". The new event's line understands English only.
- Event names, places, people, notes, searches and calendar names are the user's text:
  never logged or recorded. Tests use scratch folders and a fixed clock.
- Calendars by link (owner, 2026-12-23, step 2, built): https or webcal only (http refused,
  also on redirects), read only, each added and removed by the user, no setting. Fetched on
  their own thread when added or given a new address, when Calendar opens (or after Undo) if
  older than an hour, and with Sync now; nothing is fetched with no link. The last good copy
  stays in the 0600 store. The address may hold a secret: shown only in its editor, never
  logged. What comes is untrusted: capped, and repeats that would keep the window busy are
  refused.
- Danish holidays (owner, 2026-12-23): worked out offline, read only, off until added; Store
  Bededag to 2023 only; 1 May, 5 June, 24 and 31 December are not among them.
- Later, each its own step: Nextcloud and work accounts (passwords in the keyring),
  reminders while closed. Details: docs/plan.md ("Calendar, as
  built").

## Disk Map (owner, 2026-12-23; design 69)

- Settings > Storage has a map of the home disk and of each other drive (docs/design.md,
  "DISK MAP"), called "Disk Map" (it was "Folders by size"; search finds both). Counting starts when Storage opens and stops when it is left; one
  filesystem, hard links once; the boxes add up to what the disk reports (what could not be
  read is one grey box). The last count is kept in memory only: names are never written to
  disk, logged or recorded.
- sash-settings depends on sash-files for the Trash (Undo; Empty Trash asks first). The
  system, an app's files, the home folder and `.config`, `.local`, `.local/share`,
  `.local/state` and `.var` can never be moved to the Trash (checked again by the worker).
- Kinds go by place, as the Storage page counts them; Flatpak apps' data and Steam are apps.
  Tests use made-up disks and scratch folders only. Details: docs/plan.md ("Disk Map").
- Storage shows the drive's figures at once; what fills it is the Disk Map's count, shared by
  both pages, filling in while it runs (at most 4 threads, nice 10, each folder read once). A
  finished count shows until the new one is finished.
- Show all files (owner, 2026-12-23): only when pressed, polkit asks through Sash's agent and
  `/usr/bin/pkexec` runs `/usr/bin/find` with fixed arguments on mount points from the
  kernel's list; no Sash code runs as root and Settings never sees the password. Its output
  is client text, capped, in memory only, and stands until Count again. It adds nothing that
  can be deleted. Tests use a stand-in, never the real pkexec. Debian 13: pkexec, polkitd.

## The launcher by keyboard and dragging apps to the desktop (owner, 2026-12-17)

- The selection is sash-ui's keyboard focus (its focus ring and state). From the search
  field Down enters the grid; arrows move by position (Left and Right within a row, Up
  and Down by row, then the recent files and the footer); Home, End, Page Up and Page
  Down; Enter opens, the Menu key or Shift+F10 opens the app's menu, Escape closes.
  Typing always edits the search and selects the first result; Space in the field types
  a space.
- An app pressed and moved 8 px in the launcher, while desktop items are on, starts the
  compositor's drag of a private marker type from the launcher's surface; the launcher
  is hidden (not closed) until the drag ends, because a drag ends when the surface it
  started on goes away. A drop on the desktop adds the app's shortcut at the cell under
  the pointer (else the next free cell), like Add to desktop; anywhere else, or Escape,
  makes nothing.
- Desktop entries may have up to 2048 keys in a group (Firefox's has 567).
- Search ranks (owner, 2026-12-20: "fi" showed Calculator before Files): by the name first
  (the whole name, its start, a later word's start, the initials, anywhere inside, pieces of
  its words in order), then the generic name, then keywords (only at a word's start); ties go
  to the app launched most recently (the recents), then the shorter name, then the list.

## The menu on your name (owner, 2026-12-22; mockup 61)

- Your name in the launcher's footer opens a menu: Account settings, Lock, Log out and
  Switch to (docs/design.md, "ACCOUNT MENU"). The launcher stays open when it closes. The
  power menu keeps Lock and Log out.
- `settings.page` (every page of Settings by its fixed name, and `wallpaper`; owner,
  2026-12-23 and 2026-12-25; refused while locked) is a request, not a setting: only the shell sends it,
  sash-wm passes it to Settings only (kept at most 13 s while that starts), never stored.
- The other people come from AccountsService and logind on sash-shell's own thread. A
  person whose session runs can be switched to: yours is locked first, and logind's
  ActivateSession runs only after `locked`. One with no session is disabled ("log out
  first"). No guest. Names and session ids are never logged or recorded.
- Log out anywhere in the shell asks every window to close and ends the session when none
  is left; after 3 s (PROPOSAL) it asks, naming the windows still open (Cancel, Log out
  anyway). mod+Shift+E still quits at once.
- Tests that start an app through sash-wm set `trust.fake_starts`: never an installed
  program. Details: docs/plan.md ("The menu on your name and showing the desktop").

## The emoji picker (owner, 2026-12-22; mockup 68)

- Super+. (nested: mod+.) opens and closes it (docs/design.md, "EMOJI PICKER"). The shell
  draws it on an overlay surface that never takes the keyboard; while it is open sash-wm
  gives the keys to the shell (sash_shell_v1 version 25, shell only). Never while locked.
- Where: beside the text cursor of an app with a text field (`zwp_text_input_v3`, open to
  every client, used for the picker only: no input methods), committed as text; an app that
  says nothing: beside the pointer, typed as a key; nothing to type in: in the middle, copied,
  with a notification; a field marked as a password: it does not open.
- Sash's own apps report their text cursor (`App::text_cursor` in sash-ui): the place and
  whether it is a password, never the text.
- The list is Unicode's and CLDR's, English and Danish (`tools/emoji-data.py`, the licence in
  NOTICE); offline; emoji the font cannot draw are left out; dropped from memory on close.
- What was picked and the last skin tone per emoji are kept in `~/.local/state/sash/emoji`
  (0600); Settings > Privacy clears the picks, with Undo. What is searched for or picked is
  never logged or recorded.
- Known limits: no dead keys or paste in its search; not read out by the screen reader until
  A3. Details: docs/plan.md ("The emoji picker").

## The redesigns 76, 78, 80 and 81 (owner, 2026-12-23)

- The dock (76), the launcher (78), quick settings (80), and the clock panel and pop-ups (81)
  follow the owner's designs ("just add whatever the mockups show"); values in
  docs/design.md. They supersede the older looks of these panels (mockups 08, 09, 11, 11c, 52,
  58 and 61) where they differ.
- Dock: zone 94, windows from 107. `dock.workspaces` (its workspace numbers). Super+T gives
  the dock the keyboard; otherwise the dock never takes it. Its own menu sets its side, size,
  auto-hide and workspace numbers. sash_shell_v1 version 27: `show_desktop`, `focus_dock`
  (shell only, never while locked).
- Launcher: its own pins and folders (`~/.local/state/sash/launcher`; until changed there, the
  dock's pins) and `apps-seen` (both 0600; a broken one is kept as `.old`). Search: the name's
  start, its other parts, the generic name and keywords, then the most started, then the
  last. It also finds settings, files by name (a worker thread, capped, no index), sums
  (sash-calculator's engine; saved rates only) and apps in the catalogue. "Search the web"
  opens the browser only when pressed (DuckDuckGo, PROPOSAL). Searches and file names are
  never logged or kept. No Guest.
- `settings.page` and `calendar.day` are requests from the shell only, never stored, refused
  while locked; Software's `open` is the shell's too. A button about one subject opens
  Settings at that page.
- Low battery: one important notification at 5%; at 2% the session locks and sleeps, once per
  discharge.
- One notification per song (owner, 2026-12-23): the player's own toast for the song Sash
  shows is dropped (300 ms to know, PROPOSAL).
- Sounds (owner, 2026-12-25), superseding when one plays in "Notifications redesign": only
  with a toast that shows, one for those that come together; never for a song, an update, or
  while locked. Each one played is logged in fixed words.
- The edge of the glass (owner, 2026-12-24; docs/design.md, "THE EDGE OF THE GLASS"): one shared
  function draws the inner ring and the top highlight; sash-wm draws the outer ring and the
  shadow under the panel (`sash_blur_v1` version 2, the shell only), so no panel's size,
  margin, blur or input region changes. Window outlines, the lock screen and the opaque look
  keep their own.

## Tests touch nothing real (owner's data, 2026-12-25)

- sash-wm's tests once wiped the owner's shared login picture and played sounds. Tests that
  start a real program do it sealed (sash-wm/src/tests/sealed.rs); only a program's main.rs
  gives it the sound player, systemctl and systemd-inhibit; only the shell of a session
  sash-wm runs writes to /var/lib/sash. An older worktree's sash-wm tests are not run before
  it has these changes.

## The keyring dialog (owner, 2026-12-22)

- docs/secret-service-investigation.md, option a: the installed Secret Service (oo7,
  gnome-keyring) keeps the passwords; Sash completes it. Steps K1 (the dialog, built), K2
  (the login screen and Flatpak), K3 (NetworkManager), K4 (a Settings page); a report and a
  STOP after each.
- K1: sash-shell serves `org.gnome.keyring.SystemPrompter` (only when sash-wm runs the
  session; the name asked for without replacing another owner). Only the connection that
  owns `org.freedesktop.secrets` may ask; one question at a time, at most 8 waiting.
- A password, a new password (typed twice, never empty) or yes and no (starting on Cancel).
  Never shown while locked: the question waits and comes back empty after the unlock. The
  service's words are client text; passwords are never logged and are overwritten after use.
- Approved crates, sash-shell only: aes, cbc, crypto-bigint (with cipher, inout, ctutils,
  cmov, cpubits); ring and base64 as direct dependencies. sash-wm never has the first three
  (tools/check-deps.sh).
- Tests use a private bus, never the owner's keyring. Known limits: pinentry-gnome3 and gcr's
  ssh-agent are refused; oo7 0.7.3 gives a dead prompt after a cancelled unlock until it is
  restarted. Details: docs/plan.md ("Secret Service K1").

- The login keyring (owner, 2026-12-27): the shell opens a closed default keyring once at each login
  of a session sash-wm runs; Cancel is final for that login; startup apps wait at most 62 s
  (PROPOSAL), the desktop never. "Choose a password" only when it is certain that no keyring exists
  (keyring/look.rs), else the unlock question. start-sash sets XDG_SESSION_TYPE=wayland. Details:
  docs/plan.md ("The login keyring").

## A new user's desktop (owner, 2026-12-27)

- No pins file: the dock gets Files, Terminal, Settings, Software and the default browser, those
  installed, saved at the first start; an existing file, also an empty one, is never touched.
- No wallpaper chosen: the desktop shows `default-light.jpg` or `default-dark.jpg`
  (`/usr/share/backgrounds/sash`, drawn by `tools/wallpapers.py`) by appearance; the lock and login
  screens, and a lock preset showing the desktop's picture, always the dark one. Each file is
  swappable by itself; a missing or broken one gives its appearance's gradient; sash-wm never opens
  them. Settings has one "Default" tile and lists both files. Only pictures we may give away go in
  the repository. Details: docs/plan.md ("The default wallpaper").

## Desktop items (owner, 2026-12-15)

- docs/desktop-investigation.md, with the owner's answers. sash-shell shows the
  desktop folder (XDG_DESKTOP_DIR, else ~/Desktop) on the wallpaper's surface, on a
  grid of squircle cells; select by click, Ctrl/Shift+click and a box; move on the grid
  with the flashlight (the cells near the dragged icon show, fading with distance);
  open, rename, Trash with undo, copy, cut, paste and drag and drop as in Files (sash-shell
  uses sash-files' library; no new crate).
- An app on the desktop is a shortcut naming an installed app: a click starts the
  installed app's own entry, never the command in the file; a .desktop file naming no
  installed app is a plain file, never run.
- A copy of an installed app's own entry named exactly as its desktop file id (a
  "steam.desktop" dropped on the desktop) also stands for that installed app; the file
  is not read and its Exec never runs (owner, 2026-12-20).
- Positions are remembered as keyed hashes of the names (a random per-user key) in a
  0600 file under ~/.local/state/sash/; names are never stored, logged or recorded.
- `desktop.icons` (on by default) on the closed settings list, in Settings > Appearance;
  off, nothing is read or drawn. mod+D gives the desktop the keyboard.
- mod+D shows the desktop (owner, 2026-12-22): it minimizes every window on every monitor's
  shown workspace, then gives the desktop the keyboard; again with nothing shown, it
  restores exactly those (own leaves, stacking order, fullscreen, focus). A window opened
  in between: only what the last press put away comes back. Nothing while a tile is dragged.
- Gaps and the desktop (owner, 2026-12-15, keeping "a gap belongs to nothing"): a
  plain press in a gap between tiles, with no layer surface above it, reaches
  nothing (not the wallpaper); a drop over a gap goes to the tile it borders even
  when the wallpaper is below.

## Power (owner, 2026-12-16)

- docs/display-manager-investigation.md, part 2. sash-wm keeps the idle clock (real
  input resets it); `power.screen_off` turns the output off (DRM: the CRTC off, frames,
  the flip watchdog and recovery quiet), `power.lock` sends the existing `lock` event,
  `power.sleep` sends a new sash_shell_v1 `sleep` event (version 12) and the shell locks,
  then runs /usr/bin/systemctl suspend. The input that wakes the screen reaches no
  client. idle-inhibit is open to every client (a visible window's inhibitor stops the
  timers); ext-idle-notify is not offered. A Power page in Settings with three pickers.
  No battery, profiles or dimming.

## Login screen (owner, 2026-12-16)

- Superseded in part (owner, 2026-12-23, "Display manager"): Sash's own sash-dm replaces
  greetd, the login screen looks and behaves as the chosen user's lock screen, and the
  greeter may set more of that user's settings.
- docs/display-manager-investigation.md, part 1. greetd (root) does PAM, the session and
  the user switch; Sash's greeter `sash-greeter` (a second binary of the sash-shell
  crate, no new crate) talks to it over its socket and looks like the lock screen.
  greetd starts `sash-wm --greeter` as its user: it starts only /usr/bin/sash-greeter
  (privileged, on the fixed list), no shell, no Settings, no recovery terminal, every
  keybind off but the VT switch, no state written.
- A list of users (UID 1000 and up, a real shell; pictures from AccountsService) with
  the last one picked; a session picker over /usr/share/wayland-sessions with the last
  one picked; the chosen user's lock screen picture (owner, 2026-12-16: their shell
  keeps it as the lock screen draws it, blurred or a colour as a PNG, in
  /var/lib/sash/greeter/<uid>/, a 1777 folder the owner makes once; the
  greeter takes it only from a folder and file owned by that uid), else a built-in
  wallpaper; the lock screen's power buttons.
- User names, passwords and PAM messages are client text: never logged or recorded.
- The keyboard layout there is the chosen user's (owner, 2026-12-22): their shell keeps the
  layout and variant in the same folder as the picture (`keyboard`, trusted by the same
  rules); none shared, the system's. For this the greeter sees `sash_settings_v1` (the
  defaults) and may set only `keyboard.layout` and `keyboard.variant`; nothing is saved.
- Tests use a fake greetd socket; the first real run is the owner's. Claude never
  enables or disables a login service. A `sash.desktop` session file comes with it.

## Display manager (owner, 2026-12-23)

- sash-dm, from scratch, replaces greetd; docs/sash-dm.md has the design, the threat model,
  the first try by hand, the switch and the rescue. A root daemon that never calls PAM: each
  login attempt and each login screen is its own `sash-dm --worker` holding one PAM
  transaction until that session ends. The login screen runs as the user `sash-dm`
  (`sash-wm --greeter --backend drm`), talks over an inherited socket pair (SASH_DM_FD, given
  to /usr/bin/sash-greeter only) and names only a session's `.desktop` file. Users are UID
  1000 to 59999 with a login shell.
- A session starts only after the login screen's process has exited. What an earlier login
  screen left (processes, lingering, its runtime folder, its home but the last choices) is
  cleared before the next one. After 7 failed login screens in a row (one that shows nothing
  for 20 s counts twice) it gives up and systemd starts a text login.
- The login screen is the lock screen: the same code, look, words and behaviour, with the
  chosen user's picture, widgets, clock and settings. Their shell keeps them in
  /var/lib/sash/greeter/<uid>/ (`look`: at most 8 KiB, no paths or names; the folder is made by
  tmpfiles.d). Person and session pills only when there is a choice; other displays show the
  clock; no sound, notifications or player.
- The greeter may set, in memory only: keyboard.*, cursor.size, pointer.speed,
  .acceleration, .natural_scrolling and .tap_to_click, effects.animations, night_light*,
  monitors.primary and each display's scale, transform and position (so "the login screen
  stays at 1" and "stays upright" no longer hold).
- The keyring opens with the login password (owner, 2026-12-23): optional pam_oo7 and
  pam_gnome_keyring lines in data/pam.d/sash-dm. Flatpak's Secret portal, K3 and K4 still need
  a yes.
- From the login to the desktop with no black in between (owner, 2026-12-23): superseding "a
  session starts only after the login screen's process has exited" for Sash's own desktop: the
  login screen's sash-wm (nothing else of it) may stay until the desktop's first picture
  shows. sash-dm decides, with deadlines of its own, and passes nothing between the two; the
  desktop tells it two bytes on a pipe (ready, shown). Any other session, or any failure: the
  login screen ends first, as before.
- The login screen rises off the desktop like the lock screen (owner, 2026-12-25): it fades to
  its picture and clock; the user's own shell draws the same view (nothing passes from the
  login screen) and sash-wm lets it rise with the unlock's 233 ms and curve once the desktop
  under it is drawn. Only a picture: no keyboard, pointer or lock, in no screenshot, at most
  987 ms (PROPOSAL); a real lock ends it. Not with Animations off, through another login
  manager, or when anything about it fails. The login screen stays as it was
  ("Checking...") until the desktop is ready, fades in 144 ms, and the rise starts with the
  desktop's first frame (owner, 2026-12-25).
- Every session has a terminal of its own (7 to 12, then 13 to 62), never the login screen's;
  a terminal is hung up between two users. What sash-dm leaves running at SIGTERM is bounded
  (29 s). A desktop in front that has no working key after 8.2 s ends itself.
- Before every change to the login: the scenario in the test guest (tools/vm/login-build.sh,
  tools/vm/login.py), then the owner's try by hand, the safety timer first (docs/sash-dm.md).
  tools/check-terminals.sh is run by the owner only.
- tools/install-sash.sh installs its files and enables nothing. Claude never runs sash-dm and
  never enables, disables, starts or stops a login service. Tests use fakes: never the real
  PAM, logind, a terminal or a display. A new build is taken at the computer's next start.

## Session services (owner, 2026-12-27)

- At every login of a session sash-wm runs (never nested, the greeter or tests) the shell starts
  `sash-session.target`, PipeWire and the installed Secret Service, each only if not there; nothing
  is replaced or enabled. sash-wm stops the target when the user's last Sash session ends, waiting
  at most 2 s. Details: docs/plan.md ("Session services for every login").

## Updating while the session runs (owner, 2026-12-16)

- Apps take a new build at their next window (each window is its own process started
  from /usr/bin); open windows keep theirs until closed.
- sash-shell watches its own program file (inotify on its folder, only events naming
  it) and exits once a complete new file has settled there for 2 s (another inode,
  executable, the same owner, not writable by group or others); sash-wm's restart starts
  the new one. Never while locked or being locked, or while a password or consent
  dialog is up: it waits until they are gone. No protocol request, keybind or setting.
- sash-wm and sash-greeter take a new build at the next login.
- tools/install-sash.sh installs only the programs that differ from /usr/bin, each as a
  root-owned temporary file renamed over the old one; names on the command line build
  and install only those.

## Dock app menu (owner, 2026-12-18)

- The dock's menu on an app matches mockup 52 (docs/design.md, "DOCK APP MENU"): New
  window and the app's own actions; from two windows, up to 4 window rows with live
  previews (newest first) and Show all windows; then Pin, Add to desktop, Move, Move to
  workspace and Close window / Close all windows.
- sash-wm draws the previews under the shell's own surface (sash_shell_v1 version 20:
  `set_menu_preview`, `menu_preview_placed`, `clear_menu_previews`; shell only, at most
  4, forgotten on lock, close or surface loss, nothing drawn while locked; no window
  pixels reach the shell). `show_app_windows` opens the window switcher with one app's
  windows from every workspace. Titles are client text.
- Force quit (owner, 2026-12-22): the menu's last row while the app has a window; the first
  press asks in the row, the second ends the app (SIGKILL). The shell names only a window
  (`force_quit`, sash_shell_v1 version 24); sash-wm finds the process itself: the one that
  connected (a pidfd), or for X11 the X server's answer, never the window's own claim.
  Never while locked, never the shell. Details: docs/plan.md ("The session log and Force
  quit").

## The session log (owner, 2026-12-22)

- On DRM only (never the greeter, nested or tests), sash-wm's log and the shell's stderr also
  go to `~/.local/state/sash/logs/session.log` (0600), with the four sessions before it as
  `session-1.log` to `session-4.log`. Written and synced on its own thread, at most 4 MiB a
  file (the start and the newest lines stay). Panics are logged by place, their message only
  when it is fixed text; client text is never in it.

## Several windows of an app (owner, 2026-12-16)

- Every first-party app but Settings may have several windows (each its own process,
  started by sash-wm through sash_shell_v1 `start_new`, version 13, at most 16 per
  app). A path sent to an app goes to its most recently focused window.
- A middle-click or a Shift+click on a dock icon, or the dock menu's New window, opens
  another window of any app (a third-party app is started again). A plain click is
  unchanged. Settings is only brought forward.

## Settings to the mockups 40 to 47 (owner, 2026-12-16)

- Settings matches the mockups 40 to 47 (values in docs/design.md). Kept as before
  (owner): fixed gaps, window buttons on the left, no minimise button, three blur
  choices, and no notification text on the lock screen (its choices: hidden, count only).
- New: dock icon size, dock auto-hide, show the tray, the launcher key; the lock preset
  gains the picture source, its blur, the clock position, the date, what notifications
  show and widgets in three places (replacing one row of 6 cells).
- Built now (docs/system-settings-investigation.md, docs/privacy-updates-investigation.md):
  a Wi-Fi hotspot and VPN on/off with WireGuard import (user-owned connections), read-only
  disk encryption and firewall status, the user list with your own name and picture,
  Updates (Flatpak updates and a read-only system line). Shown as "Not available": firewall
  on/off (superseded, owner 2026-12-28: "The firewall switch"), adding users, screen recording. Left out: crash reports, "ask for the password".
  "Lock when the computer goes to sleep" shows as always (Sash always locks first).
- New keys on the closed list: `privacy.recent_files` (off hides and clears Recent in the
  launcher and Files, with Undo) and global camera, location and microphone switches
  through the portal's lockdown (they stop only apps that ask through the portal).
- The launcher's app menu gets New window while the app has a window (not Settings).
- Workspaces next (docs/display-workspaces-investigation.md), then scale, rotation, VRR
  and more than one display, each its own milestone.
- As built (2026-12-16):
  - Slow reads (Users, Privacy, Keyboard, Storage, Updates, About) run on a worker
    thread in Settings. Users changes only your own name and picture through
    AccountsService. Updates lists Flatpak user updates by `/usr/bin/flatpak remote-ls
    --updates --user` and opens Software there. Names, app ids and paths are client text.
  - Settings opens Software at Updates or at an app's page through sash-wm
    (`sash_software_v1`, version 1, like Files' open): only Settings sends; sash-wm
    accepts only "updates" or an app id, starts Software if needed, keeps at most 16
    places waiting and never logs or records one.
  - Apps lists the user's Flatpak apps with their size; Uninstall asks first and goes
    through sash-software's flatpak worker (sash-settings depends on sash-software).
  - Displays: sash-wm sends `monitor.connector` and `monitor.size_mm` (read-only, not
    settings); Identify sets `monitor.identify`, which sash-wm relays once (never at
    bind, never stored) and the shell shows as the display's number for 2 s, never while
    locked. Night light in Settings is a switch, a schedule (Always on, Manual), hours on
    a sub-page and warmth in three stops, all on the existing `night_light` keys. Scale,
    Orientation and Variable refresh rate show Not available; Balance, the input meter
    and Alerts are not built. The time zone is one long dropdown with search.
  - Network and Bluetooth (mockups 40, 41, 44, 45): Add a VPN lists the .conf files in
    ~/Downloads and ~ (no file picker); Sash parses WireGuard files itself and never runs
    their hooks; the connection is the user's only. VPNs that need a password show but
    cannot be switched on (no secret agent). The hotspot is "Sash hotspot", WPA2, a
    generated 12-letter password, the user's only; while it runs Wi-Fi counts as not
    connected. Proxy and Bluetooth file receiving show Not available. Battery comes from
    BlueZ Battery1. Pages that do not scroll keep to 12 rows and say how many are cut.
  - Lock screen page (mockup 46): a live preview, one row for the presets (Use, Delete
    with Undo, a dropdown ending in New preset), Picture, Clock and "Shown when locked";
    the widget editor (mockup 47) places widgets on the zoomed places by mouse and by
    keyboard.
  - Profile picture (owner, 2026-12-19): Users has Reset picture (AccountsService
    SetIconFile "", your own only) with Undo (the old picture's bytes kept in memory until
    Undo or leaving the page). The launcher and the lock screen show your AccountsService
    picture (its own folder only, 1 MiB cap), followed live through its Changed and
    PropertiesChanged signals on the shell's own system-bus thread and re-checked when the
    launcher opens and the screen locks; no picture or an unreadable one shows the initials.
  - Notifications: Do not disturb is relayed by sash-wm as `notifications.dnd` (never
    stored, off at each login, set by the shell and Settings only). A per-app rule is
    matched by the desktop-entry hint, else the app name read as an id, else the
    installed entry; Panel only keeps it with no banner, Off closes it as expired,
    whatever the urgency.

## Screenshots, X11 apps and screen sharing (owner, 2026-12-16)

- docs/capture-x11-investigation.md, with the owner's answers.
- Screenshots: built in. Print the whole screen, Shift+Print a region, Alt+Print a window;
  sash-wm captures in-process (a release module) and hands the shell the picture; the shell
  draws the region selector, saves a PNG (0600) in ~/Pictures/Screenshots, copies it to the
  clipboard (a shell-only request may set the selection without focus: a narrow exception)
  and shows a notification with Open.
- The Screenshot and Access portals are served by the shell with Sash's own consent dialogs;
  Settings > Privacy lists the granted apps and can remove them.
- X11 apps: Smithay's X11 window manager (the `xwayland` feature) with one shared Xwayland
  (/usr/bin/Xwayland, root-owned), started on demand (owner, 2026-12-20, "Xwayland on
  demand" below). The X11 clipboard bridge is allowed: an exception to "sash-wm never touches a
  payload", for X11 transfers only. X11 apps can see each other (inherent), never Wayland
  windows. An X11 window's pid is not trusted for the focus rules.
- As built (2026-12-16): sash_shell_v1 version 17 (`screenshot`, `screenshot_failed`,
  `take_screenshot`, `set_screenshot_selection`); the keys are global and do nothing while
  locked; the capture module is `sash-wm/src/screenshot.rs` (a release module); pictures
  for apps go to `$XDG_RUNTIME_DIR/sash-screenshots`; the Access (1) and Screenshot (2)
  backends answer only the owner of `org.freedesktop.portal.Desktop`; an unanswered dialog
  stores nothing.
- Xwayland as built (2026-12-16): never in greeter mode; an exit within 5 s of ready, a
  death before ready or a start error is a failure, retried after 0.5, 1, 2 and 4 s, and
  after 5 in 60 s it is not started again. DISPLAY goes to the shell, the apps it starts
  and the recovery terminal.
- Xwayland on demand (owner, 2026-12-20), as built: at login sash-wm takes the display (its
  lock and socket file, no abstract socket) and gives out DISPLAY; the first X11 app's
  connection starts Xwayland, which gets that listening socket (`-listenfd`) and accepts the
  waiting app itself. Smithay's `XWayland::spawn` is kept (its client data is what
  `X11Wm` needs) with PATH set to a root-owned shim, /usr/lib/sash/xwayland/Xwayland
  (data/xwayland, installed by tools/install-sash.sh), which adds the socket. Xwayland is
  ended 30 s after the last X11 app left (sash-wm counts the connected sockets at every
  address it bound the display's socket at, X<n> and its fresh and aside names, in
  /proc/net/unix every 5 s while it runs (owner, 2026-12-20: a renamed socket keeps its
  bound name, so counting X<n> alone ended Steam's server after 35 s); Xwayland's own `-terminate`
  never fires because Smithay 0.7's window manager connection counts as a client) and the
  display waits again: the same number, DISPLAY unchanged. An idle end is no failure; each new Xwayland gets a fresh xwayland_shell state
  (Smithay's keeps old serials, which a restarted Xwayland reuses). Whenever sash-wm lets an
  Xwayland go (exit, crash, idle end; not a failed start), a fresh socket is renamed over
  X<n> before the old instance is dropped, so a server that lingers keeps only an
  unreachable socket; the idle end does not wait for the old server's end.
  An X lock is read only when it is a plain file of at most 11 bytes, anything else means the
  number is taken; the X socket folder must be root's or the user's own, and sticky if others
  may write to it, else there are no X11 apps.
  After giving up the display's socket goes, so apps are refused at once. Without the shim
  Xwayland starts at login and is restarted 0.5 s after an exit, as before. Details:
  docs/plan.md ("Xwayland on demand (owner, 2026-12-20), as built"). Transients, dialogs, utility, splash, toolbar, modal
  and fixed-size X11 windows float; override-redirect windows are placed as asked and
  never managed; Motif "no decorations" means no bar; title and WM_CLASS are client text.
  A second seat with no global (`sash-x11-focus`) only gives X input focus. The clipboard:
  CLIPBOARD only, set, announced or read only while an X11 window has the keyboard, the
  M10 caps, X reads sharing one rate; `smithay::xwayland` logs capped at error. Scale 1
  only.
- Screenshot tool (owner, 2026-12-19, mockup 56; docs/design.md "SCREENSHOT TOOL (mockup
  56)"), superseding the keys and the notification above: Print opens the tool over a frozen
  picture (Area, Window, Screen; delay none, 3 or 10 s; a copy toggle; the mode, area and
  options kept for the session only); Shift+Print takes the whole screen and Alt+Print the
  focused window at once. Pictures are saved as "Screenshot YYYY-MM-DD HH-MM-SS.png", copied,
  and shown on a card (Open, Show in Files, Delete to the Trash with Undo) in the banners'
  place. sash_shell_v1 version 21: `screenshot_window` (sent only with Print's own picture, at
  most 64, never while locked) and `take_window_screenshot` (shell only, refused while
  locked). Locking closes the tool, the countdown and the card. Not built: showing the
  pointer, Save to another folder, dragging from the card. An app's Screenshot portal request
  keeps the old region selector. mod+Shift+S opens the tool like Print, for keyboards
  without a Print key; nothing while locked (owner, 2026-12-19).
- Screen sharing after screenshots: ext-image-copy-capture-v1 for the shell only, the shell
  serves ScreenCast and produces the PipeWire stream (the pipewire crate, MIT; trixie
  libpipewire-0.3-dev, libspa-0.2-dev, libclang-dev to build); a picker every time; a dock
  indicator with Stop.

## Workspaces (owner, 2026-12-16; W1 built)

- docs/display-workspaces-investigation.md. Dynamic per monitor: one empty workspace at the
  end; an emptied workspace closes when left (never while shown); numbers are positions.
- Each workspace has its own tree, floating windows, focus history, snapped groups and
  fullscreen. Each workspace has its own mode (owner, 2026-12-19, superseding "the
  default mode stays per monitor"); the per-monitor default mode is what new workspaces
  start in. Float all, tile all and the quick settings Layout switch act on the shown
  workspace (superseding "per monitor").
- Windows on a hidden workspace are not drawn, get no frame callbacks, get the xdg
  suspended state, hold no idle inhibition; their popups are dismissed.
- An xdg-activation for a window on another workspace marks it needs-attention and does
  not switch; a dock click or a second start of the app switches.
- Keys: mod+1..9 go to a workspace (past the end: the empty one), mod+Shift+1..9 send the
  focused window there, mod+scroll steps. Alt+Tab lists the shown workspace. No switch
  animation yet. A dialog moves with its parent's family.
- Known limit: a window that unmaps on a hidden workspace and maps again returns on the
  shown one.
- W2 (built): sash_shell_v1 version 16: `workspaces` and `window_workspace` events, sent
  only on change; `activate_workspace` and `move_to_workspace`. The dock shows a capsule of
  workspace chips after the tray and lists windows from every workspace; an app only on
  other workspaces shows a hollow dot, and a click on it shows its workspace. A single
  window's menu has "Move to workspace N".
- W3 (built): the workspace switcher on Super+Tab and Super+Shift+Tab (nested:
  mod+Ctrl+Tab and mod+Ctrl+Shift+Tab, every build), like the window switcher: sash-wm
  draws each workspace's live windows into the cards the shell's panel reports. It opens
  on the next workspace, wraps, switches on a tap under 120 ms and when the key is let
  go; Esc cancels; pointing selects, a click switches. mod+1 to mod+9 show it for 600 ms
  without input. Not built: icons on the tiles, dragging onto a card, the swipe, other
  workspaces' windows in the window switcher.

## Window switcher (owner, 2026-12-15)

- Mockup 31 (docs/design.md, "WINDOW SWITCHER"): Alt+Tab, most recently used first,
  on the previous window; a tap under 120 ms switches without showing; Tab,
  Shift+Tab and the arrows move; Q closes the selected window and keeps it open; Esc
  cancels; letting go of Alt switches; pointing selects, a click switches.
- sash-wm owns the switcher and draws the live previews into the rectangles the
  shell's panel reports (sash_shell_v1 version 10); the shell draws the panel.
- Superseded (owner, after W3): Super+Tab is the workspace switcher ("Workspaces").

## A comprehensive Settings (owner, 2026-12-13)

- docs/settings-investigation.md accepted ("yes on all"). Steps, a report and a STOP
  after each: S1 (Bluetooth pairing and forget; the default sound output and input;
  Network forget and details; Storage; About; the keyboard shortcut list; clearing
  recent files), S2 (default apps and startup apps), S3 (Displays for one monitor),
  then the polkit agent investigation; the rest after its own investigation or
  milestone (night light, idle and power, scale, arrangement, per-app volume, app
  permissions, editing keybinds).
- Default apps: Settings writes `[Default Applications]` in ~/.config/mimeapps.list
  (atomically, keeping every line it does not own). Startup apps: sash-shell starts
  XDG autostart entries at login.
- Displays: the M9 rule "mode selection, no setting" is lifted: under "monitors" the
  resolution and refresh can be chosen; sash-wm validates the mode as at startup and
  goes back to the previous one by itself after 15 s unless the change is kept.
- New pages not in the mockup are wanted: Date and time, Power. New settings on the
  closed list: a 24-hour clock, night light, screen-off and sleep timers (their keys
  and values proposed when built).
- The polkit agent is investigated (a trust question, report first) after S3.
- A password prompt nobody answers never counts as a wrong password (owner, 2026-12-28): polkit's
  helper starts with the first answer, never with the prompt; a password handed over is always
  checked to the end. Sash never resets faillock. A request from systemd ends after 24 s and the
  prompt says so (PROPOSAL). Test: `tools/vm/arch.py`, run "prompt". Details: docs/plan.md ("A
  password prompt nobody answers").
- The polkit agent (built 2026-12-14, docs/plan.md "P1"; verified by the owner against
  the real polkitd 128, 2026-12-19): it follows polkitd restarting (the Authority's owner
  is watched; what was pending is cancelled and the new owner is registered with).
- Updates: the page stays and explains that updates come from the system's package
  manager.
- Unchanged: names of nearby Bluetooth devices, audio devices, networks and apps are
  client text, never logged or recorded; tests never reach the owner's buses;
  destructive actions that cannot be undone (forget a device or a network) ask first.

## The remaining Settings pages (owner, 2026-12-14)

- docs/settings-pages-investigation.md accepted. Order: per-app volume, night light, a
  lock screen then idle and power, app permissions, editing keybinds, then scale and
  arrangement (each its own milestone). A report and a STOP after each.
- New settings on the closed list: `night_light` (off, on, scheduled),
  `night_light.from` and `night_light.to` (30-minute steps; default 20:00 and 07:00),
  `night_light.warmth` (3 to 5 stops, proposed when built); `power.screen_off` (never,
  1, 2, 5, 10, 15, 30 min; default 10), `power.sleep` (never, 15, 30, 60, 120 min;
  default never). Screen off and sleep come only after the lock screen.
- App permissions: the toggles on Software's app page; Settings' Privacy page lists
  the apps and opens Software at each.
- Editing keybinds: the VT switch, quit and the recovery terminal stay fixed (and
  mod+F11 in debug builds).

## The firewall switch (owner, 2026-12-28)

- docs/firewall-investigation.md, steps 1 to 3 built. Settings > Privacy and security > Firewall
  switches ufw or firewalld where the computer has one, Sash's own rules only where there is
  neither; never two. Off until the person turns it on. A person's own nftables or iptables rules
  are never touched and give no switch.
- systemd is asked over D-Bus (`sash-settings/src/systemd.rs`, shared with "Update everything"), on
  fixed names only: ufw, firewalld, sash-firewall and sash-ufw (`ufw --force enable`, never
  enabled). One password a press. The row shows what systemd says, a restart included.
- Sash's rules: `data/firewall/firewall.nft`, one table, never "flush ruleset"; SSH is blocked too
  and the row says so. Firewall state, rules and addresses are never logged.
- Tests never touch the host's firewall: a stand-in systemd, and the Arch guest
  (`tools/vm/arch.py`, runs "firewall-rules" and "firewall").
- The Wi-Fi hotspot does not work while ufw is on; Settings says so. Rules for it in the person's
  ufw (asked first) and exceptions (LocalSend, Steam, SSH) are a later step. Details: docs/plan.md
  ("The firewall switch").

## Lock screen customization (owner, 2026-12-15)

- The lock and login screens have the accent chosen in Settings (on the login screen the chosen
  person's), always its dark value; the clock view has nothing in it (owner, 2026-12-28).
- docs/lock-screen-customization-investigation.md, with the owner's answers. Presets
  (a lock wallpaper, "also the desktop wallpaper", widgets) are made, edited, used and
  deleted only in Settings (a Lock screen page with live previews); a new preset
  starts empty; at most 8.
- Superseded (owner, 2026-12-16, mockup 47): the widgets sit in three places (left and
  right 3 x 2 cells, the centre one 2 x 1 under the cards), side sizes 1x1, 1x2, 1x3,
  2x1 and 2x2 (rows x columns); old one-row presets are moved into the places.
- The preset also holds the picture source (desktop, colour, folder, its own), its blur,
  the clock position (top, middle, bottom left), the date, and what notifications show
  (count or hidden). Only the music widget takes input
  while locked. The preset format leaves room for the clock's style later.
- New keys on the closed settings list: `lock.preset` and `lock.preset.1` to
  `lock.preset.8` (validated by sash-wm, which never opens their paths).
- The lock screen shows no account name; the avatar sits in the bottom left corner
  (centred above the password field when the clock is in the bottom left).
- Weather is a widget that can be turned off completely; its provider is investigated
  and reported first (K4). Steps K1 to K4, a report and a STOP after each.

## Window manager answers (owner, 2026-12-14)

- Apps started from a terminal: a new window whose process descends from the focused
  window's process counts as user-started (open question a).
- Minimize in tiling stays as built: the window keeps its leaf as a placeholder
  (open question b).
- No raise on focus in floating mode: a click raises (open question c).
- Resize zones on screen edges stay as built (left to Claude): a tiled window has
  none on an edge on the usable area's boundary; snapped and maximized windows keep
  theirs, and a resize from one unsnaps.
- Order: snapped groups (G2), then the token focus rule (G1); a report and a STOP
  after each.

## Session lock and lock screen (owner, 2026-12-14)

- docs/lock-screen-investigation.md, with the owner's answers. ext-session-lock-v1, the
  shell's role only, served by sash-wm itself (not Smithay's session lock). From the
  request on, nothing of the session gets input or frame callbacks; with Animations
  on, the session stays drawn under the lock screen while it drops in (at most 500 ms
  waiting for its first picture, then 233 ms), and `locked` is sent only after a frame
  showing only the lock surface; with Animations off, or when the output shows
  nothing, nothing of the session is drawn from the request on (owner, after L2).
  Unlocking, the lock screen's last picture rises off the top over the live session.
  Every keybind is off except the VT switch; the clipboard is offered to nobody; the debug
  recorder records no key. `locked` after a frame showing only the lock surface was
  presented (or at once while nothing is shown). Only the confirmed lock unlocks; a
  locker that goes away leaves the session locked, and the shell is restarted with no
  cap while locked.
- The lock screen lives in sash-shell; the password is checked through PAM (sash-shell's
  own small FFI, no crate; service `login` until packaging brings its own). It always
  locks before sleep. After 15 s with no input only the clock shows; any key or click
  brings back the password field, the power buttons and the rest, except a click on the
  media card, which works the card (owner, 2026-12-14).
- Design: the mockup 18 (docs/design.md, "LOCK SCREEN"), in DM Sans (owner). It shows
  notifications: per app its name, icon and a count, never the text; none with Do not
  disturb. The password view is designed by Claude to match the theme (accepted by the
  owner after L2). No scrim (owner, 2026-12-14). The views change by fading, in
  place: the password field comes in where the hint was and nothing above it moves
  (owner, 2026-12-15; docs/design.md, "Motion of the lock screen").
- Keys (owner): mod+L locks. mod+arrows move focus while the focused window is tiled
  (also when it is maximized; owner, after L2) and snap while it floats;
  mod+Shift+arrows swap tiled windows (superseded, owner 2026-12-16: they move the
  focused tile one place, "Moving tiles"). No key maximizes a tiled window (the bar's
  button does; owner, after L2). Superseded: focus on
  mod+H/J/K/L, swap on mod+Shift+H/J/K/L, and mod+arrows floating a tiled window to snap
  it (M5, "mod+Left/Right on a tiled window floats it, then snaps").
- Steps L1 (sash-wm's locked state, built) and L2 (the lock screen, the keys); a report
  and a STOP after each.
- Key repeat in sash-ui (owner asked, 2026-12-14): held keys repeat at sash-wm's rate;
  only arrows, Backspace, Delete, Page Up and Down, and text; never Enter, Space,
  Escape, Tab or shortcuts. The key that wakes the lock screen is never typed.

## The media card (owner, 2026-12-14)

- docs/media-investigation.md accepted ("yes on all"). A card under the lock screen's
  notification cards, to the mockup 18 export with the media card (values in
  docs/design.md), in both views; the lock screen only (quick settings keeps "no media
  card"; superseded, owner 2026-12-15: quick settings has it too).
- MPRIS 2 over the session bus through sash-shell's zbus thread (no new crate): the
  player playing, else the last one that played while it is Paused; none or Stopped,
  no card. Previous, play/pause and next work while locked (D-Bus calls to the player,
  never input to a window); the bar only shows.
- Title, artist and the player's name show on the locked screen (owner); they are
  client text, never logged or recorded. The icon comes from the player's
  DesktopEntry through the existing app lookup.
- Art only from `file://` URLs to regular files, with size and pixel caps; never
  fetched over the network (no https covers: the player's icon instead). Superseded
  (owner, 2026-12-16): covers a player names by `https://` URL are fetched while
  `media.online` is on (Settings > Privacy > Online information, default on); off,
  nothing is fetched and the covers kept are forgotten. HTTPS only (redirects too, at
  most 3), 10 s, the same byte and pixel caps, a generic user agent, two fetches at a
  time on their own threads; covers kept in memory only (16), never on disk; URLs never
  logged. HTTP through ureq and rustls as Software uses them (sash-shell's own
  dependency). The lock screen and quick settings share it.
- The notification cards take the export's glass too: rgba(21, 25, 28, 0.5) over blur
  34 at saturation 140%, an inner edge white 14% (owner).
- Tests use a stand-in player on a private bus, never the owner's session bus.

## BSP tiling (M3)

- The BSP tree is plain data in its own module, with no Smithay types,
  and independent of window mode. Each leaf holds a window id and a
  tiled/floating flag; only "tiled" is used until M4.
- The `Layout` trait is the interface M4's floating layout also
  implements.
- Superseded (owner, after the design phase): where a new tiled window
  goes, see "Window manager requirements" (diagonals and a centre zone,
  a minimum tile, gap and dock cases). The no-moved-pointer rule stays.
- New window: splits the tiled window under the pointer, otherwise the
  focused leaf (owner, after stage C run 1: rule A), along the longer
  side of its rectangle, ratio 0.5; the new window becomes the second
  child and gets focus when it maps (see "Focus on open"). With no
  windows, it fills the output. "Under the
  pointer" means the tile that contains the pointer position, also when a
  floating, maximized or fullscreen window is drawn above it; the
  pointer outside every tile (or no pointer) means the focused leaf. A
  pointer that has not moved since sash-wm started counts as no pointer
  (owner, after m9c). This holds for every new tiled window, also one
  spawned by a keybind. No preselect keys. A new window while the
  default mode is floating still gets its placeholder next to the
  focused leaf.
- Superseded in part (owner, after the design phase): only windows the
  user started take focus when they map ("Window manager requirements").
- Focus on open (owner, M9e): focus (keyboard and keybind target) stays
  on the previous window until the new window maps (its first buffer
  commit), then moves to it. Keys typed before the map go to the old
  window; nothing is queued. A window closed, or whose client crashes,
  before it maps leaves focus where it was. Of several windows opening
  at once, focus ends on the last one that mapped. Until the map, the
  "focused leaf" of rule A is the previous window.
- Rule A, documented behaviour (owner, after m9c; not bugs):
  - A pointer resting over another window decides keybind spawns too:
    mod+Return splits the tile under the pointer, not the window being
    typed in, and focus moves to the new window there.
  - Repeated spawns with a parked pointer keep cutting the same area:
    the new window is the second (right or lower) child, a point on a
    split line belongs to it, so the pointer stays in the newest tile
    while other tiles stay large.
  - Recorded alternative, not implemented: use the pointer only if it
    moved in the last few seconds, else the focused leaf.
- Integer geometry only: the first child gets the floor, the second the
  remainder, so rectangles cover the output exactly.
- Close: the sibling takes the parent's place. Focus goes to the most
  recently focused window in that sibling subtree.
- Focus move (left/right/up/down): the neighbouring leaf whose edge
  overlaps the focused leaf's span, nearest first, ties broken by most
  recently focused. No wrap-around.
- Swap exchanges the windows in two leaves; the tree structure stays.
  Superseded (owner, 2026-12-16): no swap; the keys move a tile ("Moving tiles").
- Client min/max size hints are ignored while tiled (known limit);
  M4's forced-floating rule covers fixed-size windows.
- No gaps, borders, resize-by-keybind or workspaces. Fixed constants
  only, no new settings.
- Resize synchronisation: configure every affected window in one batch.
  Until a client commits a buffer at the new size, draw its last buffer
  at the new rectangle's origin, clipped to the rectangle. The part it
  leaves uncovered is filled with the theme's page (a glass window: the
  glass tint), through the window's rounded shape, below its surfaces
  (under the dim and outline); never on a fullscreen window or while the
  window animates; client pixels are never sampled (owner, 2026-12-20).
- Layout updates keep running while the output is hidden (requests are
  served; only frame callbacks stop).
- Owner decisions (M3):
  - A square leaf splits side by side (width >= height -> left | right).
  - Swap: focus follows the moved window.
  - Focus-move ties with no focus history: position decides (topmost
    for left/right, leftmost for up/down).
  - Tiled windows get the xdg_toplevel tiled states in configures.
  - A client that unmaps (null buffer) leaves the tree like a close and
    is inserted as a new window when it maps again.
  - Dialogs and transients tile like any window until M4.

## Floating (M4)

- Per window: tiled or floating, plus a separate forced-floating flag.
  Still one `Layout` trait and exactly two modes.
- Forced floating: xdg_toplevels with a parent (dialogs), and windows
  whose min and max size are equal and non-zero. Re-checked on every
  commit; when the reason goes away, the window follows its own
  tiled/floating state again. Centered over the parent (or on the
  output if none), whatever the default mode. mod+F does nothing on a
  forced-floating window; tile-all never touches it.
- The per-monitor default mode (tiled at startup) decides how new
  windows start. No other setting: every step size and timeout is a
  constant. Until the settings protocol exists, mod+Ctrl+D toggles the
  default in debug builds only.
- Bulk actions per monitor: float-all starts each window at its current
  tiled rectangle; tile-all restores the tree.
- Lossless toggling: the BSP tree and each window's last floating
  rectangle are kept ("identical tree" definition in docs/plan.md). The
  first time a tiled window floats it keeps its current tile rectangle.
- New floating window: the client chooses its size (configure 0x0),
  clamped to min/max and the output. The first is centered on the
  output; the next ones cascade by 32 px and wrap back to the center
  when they would leave the output. Superseded (owner, M18c): 34 px.
- Floating windows draw above tiled ones, are not clipped to tiles, and
  keep at least min(64, size) px visible on the output on each axis
  when moved. An output resize clamps them back. Superseded (owner,
  M18c): 55 px.
- Top edge (owner, after M9 stage B): a floating window's top edge never
  goes above the top of the output's usable area (the whole output
  until layer-shell exclusive zones exist), in any operation: mouse
  drag, keyboard move, resize, restore from a snap or maximize, client
  move and resize requests, output resize. The sides and the bottom keep
  the 64 px rule. A resize by the top edge stops there (the window gets
  shorter; it is not pushed down).
- Superseded in part (owner, 2026-12-10, after the first hardware run of
  the desktop): mouse drags are exempt. A mouse move (title bar, mod+drag,
  an app's own move request, pulling a window out of a snap) and a mouse
  resize by the top edge may take the top edge above the usable area; only
  the visibility rule (55 px inside) holds there, as on the other edges, so
  the drag stops when the pointer reaches the top. Keyboard moves and
  resizes, restore from a snap or maximize, client size changes and output
  or usable-area changes keep the rule; none of them pushes a window that a
  drag left above the top further up, and only a real change of the usable
  area moves it back down.
- Superseded in part (owner, 2026-12-10, after the dock's first hardware run: a
  drag towards the dock stopped 55 px above it while the pointer went on): a
  mouse drag is bounded at the bottom only by the pointer (the window goes under
  the dock until the pointer reaches the screen edge; the layout keeps its top
  edge on the output), and on the left and right by 55 px inside the whole
  output, not the usable area. Keyboard moves and resizes, restores and client
  changes never push a window a drag left beyond the usable area further out and
  never pull it back in; a real change of the usable area moves it back inside.
- Z-order: one list per monitor of floating windows. Focusing or
  clicking a window raises it. Pointer hit-testing uses the topmost.
- Superseded in part (owner, after the design phase): focus follows the
  cursor, sloppy, when that setting is on ("Window manager
  requirements"); clicks still raise.
- Click-to-focus for all windows: a plain click focuses, raises and is
  delivered to the client; mod+click starts a move/resize and is never
  delivered.
- Close: closing a tiled window keeps the M3 focus rule; closing a
  floating window focuses the most recently focused window.
- Directional focus (mod+H/J/K/L) considers every window by geometry: a
  candidate's center lies past the focused window's center in that
  direction and the perpendicular spans overlap; nearest by edge gap
  (overlap counts as 0), ties by most recent focus, then position.
- Mouse: mod+left-drag moves. On a tiled window the press floats it at
  its tile rectangle (owner decision: on press, not on first motion).
  mod+right-drag resizes a floating window; the edge or corner comes
  from the pointer's cell in a 3x3 grid over the window, the center cell
  uses the bottom-right corner. Min/max sizes are respected.
- Client xdg_toplevel.move is handled; on a tiled window it floats the
  window first. xdg_toplevel.resize is handled for floating windows and
  ignored for tiled ones. show_window_menu is ignored (superseded, owner
  2026-12-25: "One window bar").
- Keyboard move on a tiled window floats it first. Keyboard resize of a
  tiled window moves splits instead (see "Tiled resize (M6)").
- Swap works on tiled windows only: with a floating window focused it
  does nothing, and floating windows are never swap candidates.
- An output resize clamps floating windows with the same 64 px rule
  and the top-edge rule (moved just enough, size kept).
- mod+Tab / mod+Shift+Tab: hold-to-cycle. While mod is held, each press
  steps through a frozen most-recently-used snapshot, focusing and
  raising as it goes; releasing mod commits the choice. Superseded (owner,
  2026-12-15): the window switcher on Alt+Tab ("Window switcher").
- Known limits: client fullscreen and maximize requests are not handled
  (M5 snapping covers them); border hit zones for resizing come with
  decorations.

## Snapping and fullscreen (M5)

- Superseded in part (owner, after the design phase): snapped windows
  form groups, snap zones are tree-compatible (halves, thirds,
  quarters), and maximize has the gaps ("Window manager requirements").
- Snapped and fullscreen are states of a floating window, not layout
  modes: there are still exactly two modes.
- Snap zones are data: a table the settings protocol will edit later
  ("snap zones" is on the closed settings list). No UI, no config file,
  no new settings.
- Seven default zones, as fractions of the output, integer geometry
  only (halves and quadrants use the floor/remainder rule and cover the
  output exactly): top edge = fullscreen (whole output), left edge = left
  half, right edge = right half, four corners = four quadrants. No
  bottom-edge zone.
- Triggers during a window drag (constants): pointer within 64 px of
  two output edges = corner; otherwise within 8 px of the top, left or
  right edge = that edge's zone. Corners win over edges. Superseded
  (owner, M18c): the corner trigger is 55 px; the edge trigger stays 8.
- While the pointer is in a zone, a preview rectangle is drawn: fill
  #0A84FF at 30% alpha plus a 2 px border at 80% alpha. Plain rectangle,
  no blur, rounding or animation. Superseded (owner, M18b): the accent at
  12% with a 1 px accent edge at 60%, rounded like the window ("Theme,
  decorations and focus (M18b, owner)"). It disappears when the pointer leaves
  the zone or the drag ends. Releasing inside a zone snaps the window;
  dragging a tiled window to a zone floats and snaps it.
- A snapped window remembers its pre-snap floating rectangle and its
  zone. Dragging it away restores that size; the grab point keeps its
  relative horizontal position under the pointer, and vertically the
  window is clamped by the top-edge rule (owner, after M9 stage B).
  Tile-all then float again restores the zone, recomputed from the
  current output size; an output resize recomputes every snapped window
  from its zone.
- Edge snapping: during a mouse move or resize of a floating window,
  its edges snap to the output edges and to edges of other visible
  windows within 12 px (constant; superseded, owner M18c: 13 px), nearest
  first. Shift held during the
  drag disables it. Not applied to keyboard moves. Superseded (owner,
  2026-12-13): there is no edge snapping anywhere; a dragged or resized
  window stays where the pointer puts it. Snap zones are unchanged.
- Client fullscreen and maximize requests are handled (set/unset
  fullscreen, set/unset maximized) with the right configure states.
  Until layer-shell exists both fill the whole output.
- A fullscreen window is above all other windows. One per monitor: a
  new one replaces the old, which returns to its previous state. A tiled
  window going fullscreen keeps its leaf and tile; leaving fullscreen
  restores it. Focusing another window (key or click) ends the old
  window's fullscreen. Closing a fullscreen window restores the layout.
- Snap keybinds: mod+Left/Right/Up/Down, by the state table in
  docs/plan.md (owner-approved).
- Snap keybinds from quarters (owner, 2026-12-20): the arrow toward the side edge a
  quarter touches takes that whole side (top-left + Left: left half), and Down from a
  top quarter goes to the bottom quarter below it, then the half, then restore. The
  updated table: docs/plan.md (M5, "Keybind state table").
- Owner decisions (M5):
  - The top zone is a maximized snap: a whole-output rectangle with the
    xdg maximized state, normal stacking, not ended by focus changes.
    Client set_maximized is the same. Only set_fullscreen gives the
    fullscreen state. (Confirmed by the owner after M5.)
  - Maximize (client or mod+Up) on a tiled window keeps its leaf and
    tile; unmaximize returns it there. It never floats by maximizing.
  - Superseded in part (owner, 2026-12-12, after kitty opened maximized
    over the tiles: it asks for it about 0.2 s after its first frame when
    it last closed maximized): an app's own maximize request is ignored on
    a tiled window and before a window first appears; the window stays in
    its tile and gets a configure saying it is not maximized. mod+Up and
    the bar's button still maximize; floating windows still obey their
    app; un-maximize and fullscreen requests are unchanged. A refused
    state request always gets a configure in reply.
  - mod+Left/Right on a tiled window floats it, then snaps. From a
    maximized tiled window, mod+Left/Right floats it (pre-snap rect =
    its tile) and snaps to the half.
  - Keyboard move/resize or mod+right-drag resize of a snapped window
    unsnaps it and continues from its snapped rectangle; the pre-snap
    rectangle and zone are forgotten.
  - Snapped halves and quarters get the xdg tiled states for each edge
    on an output edge; the maximized snap gets the maximized state.
  - A fixed-size window that asks for fullscreen gets it: above all,
    centered at its own size, with an opaque black backdrop over the
    rest of the output.
  - mod+Tab previews do not end fullscreen; only the committed choice of
    a different window does.
  - Edge snapping to another window's edge only when the two windows
    overlap on the other axis; output edges always count. (Superseded,
    owner 2026-12-13: no edge snapping.)
  - Dialogs snap like any floating window; fixed-size windows never
    snap (no preview, snap keys and maximize do nothing), but are
    granted fullscreen.
  - The snap preview is drawn above all windows except the dragged one.
  - Dragging a snapped window restores its pre-snap size on the first
    pointer motion, not on press.

## Tiled resize (M6)

- Resizing a tiled window changes the ratio of the split on the side
  being resized. Keys: the floating resize keys (mod+Ctrl+Shift+H/J/K/L,
  40 px per step; superseded, owner M18c: 34 px) also resize tiled windows by moving the nearest split
  in that direction. Mouse: mod+right-drag on a tiled window uses the 3x3
  grid: an edge cell moves that edge's split, a corner moves both, the
  center moves the bottom-right.
- Ratios are exact fractions or fixed-point, never drifting floats.
  Rectangles keep the exact-coverage rule. A tile is never smaller than
  64 px on an axis (constant); if the output is too small for that, the
  tiny-output rule applies. Superseded (owner, M19b): 233 x 144 on the
  visible rectangle, or the client's minimum ("M19b, placement at the
  pointer").
- Edges on the output boundary do nothing. Lossless toggling keeps
  ratios.
- Resize applies live while dragging; configures are batched per frame
  (at most one per window per frame).

## Debug-only tools

- Offscreen capture (SIGUSR1, see Screenshots) and synthetic input (a
  unix socket in $XDG_RUNTIME_DIR, mode 0600, feeding the same input
  handlers as the backend) exist in debug builds only and are never
  compiled into release builds; a check enforces this.
- In release builds SIGUSR1 is ignored (SIG_IGN, via nix as a direct
  dependency), not the default action.
- The release check is tools/check-release.sh; GitHub Actions runs it
  with build, clippy, fmt, test and cargo deny.
- Owner decisions (M6):
  - Tiled keyboard resize has the floating meaning: L wider, H narrower,
    J taller, K shorter, by moving the window's right (L/H) or bottom
    (J/K) edge's split; nothing if that edge is on the output boundary.
  - Configures from pointer drags (floating and tiled) are batched once
    per presented frame, with a 16 ms timer fallback while the output
    is not presenting. Keybind actions stay immediate.
  - Mouse bindings are rows of the same keybind table and doc.
- Owner decisions (M6 review):
  - Client xdg_toplevel.resize on tiled windows stays ignored.
  - Mouse bindings ignore Shift: confirmed.
  - GitHub Actions is blocked by account billing; ignore it. The local
    debian:trixie container build is the compatibility check.

## Popups (M7)

- xdg_popup with xdg_positioner: anchor, gravity, offset, size and
  constraint adjustments (slide, flip, resize in x and y), reposition
  requests, nested popups, popups on tiled and floating windows,
  tooltips (no grab) and grabbed popups (menus, dropdowns).
- Smithay's documented popup support is used (positioner math,
  PopupManager, popup grabs); sash-wm's own code is written from its own
  understanding (originality rule).
- Placement: relative to the parent surface, constrained to the output
  area; the adjustments follow the protocol's order (flip, then slide,
  then resize, per axis; a flip that does not remove the constraint is
  reverted).
- Rendering: a popup draws directly above its parent window in stacking
  order (tiled windows: see the owner decisions below) and is not
  clipped to the parent's tile. A fullscreen window's
  popups draw above it. Popups follow their parent when it moves,
  resizes, snaps or changes layout.
- Input: pointer hit-testing finds the topmost surface including popups,
  also outside the parent's tile.
- Grabs: a grabbed popup takes keyboard focus. A click outside the popup
  chain dismisses the chain with popup_done, innermost (topmost) first
  as the protocol requires; that click is not delivered to the window
  underneath. Focus returns to the parent. Tooltips never take focus.
- Keybinds and popups (owner decision): every keybind action and every
  mod+drag start first dismisses the popup chain of the window it acts
  on (the focused window; for mod+drag, the dragged window). Exceptions:
  keyboard resize and mod+right-drag resize keep the popups open and
  they follow the parent; the debug default-mode toggle changes nothing
  on screen and dismisses nothing.
- Lifetime: the parent unmapping or being destroyed dismisses its
  popups. Destroying a popup that is not the topmost gives the protocol
  error not_the_topmost_popup. An invalid grab serial, or a grab whose
  parent is not the topmost popup, dismisses the popup per protocol.
- Output resize or hidden output: popups are re-constrained; a hidden
  output still serves requests and sends no frame callbacks.
- No new settings.
- Owner decisions (M7):
  - Parent changes (move, resize, snap, layout): reactive popups
    (set_reactive) are re-constrained to the output with a new
    configure; non-reactive popups keep their position relative to the
    parent and follow it.
  - Output resize: reactive popups are re-constrained; non-reactive
    popups are dismissed (popup_done). Smithay 0.7, following the
    protocol, refuses a new configure for a non-reactive popup.
  - Tiled windows have no z-order among themselves, so popups of tiled
    windows are drawn and hit-tested above every tiled window, below
    maximized, floating and fullscreen windows. Popups of other windows
    are directly above their parent.
  - A popup whose parent toplevel is not mapped is dismissed at once
    (popup_done); it is never shown.
  - Popups are dismissed innermost first (the brief contradicted
    itself; the protocol rule wins). Confirmed by the owner after M7.
  - Known limit: on toplevels, the part of a subsurface outside the
    window's own rectangle does not receive pointer input.
  - Smithay 0.7 does not expose a client's xdg_wm_base, so sash-wm
    dispatches xdg_wm_base itself (forwarding to Smithay) to record it
    and post not_the_topmost_popup.

## Debug recording (owner, after stage C run 1)

- Behind the cargo feature `debug-record`, off by default and never in a
  release build (a release build with the feature fails to compile).
  Enabled at runtime only by `SASH_DEBUG_RECORD=<dir>`; the directory is
  created with mode 0700 and refused if it lies inside a git work tree
  (never inside the repo). A banner at startup says it is on and what it
  records.
- Compositor-level data only. Keyboard: chords (a key pressed with Ctrl,
  Alt or Super held), modifiers and non-printing keys by name; plain
  printable keys (Shift alone counts as plain) are logged as "printable"
  with a timestamp, never by identity. Full key names only with
  `SASH_DEBUG_KEYS=full`, with a warning at startup.
- Screenshots only through the offscreen render path, never the host
  screen: on the hotkey, and after each layout change at most one per
  second and 100 per session, scaled to at most 1920 px wide.
- Screenshot contents (owner, after stage C run 1): by default plain
  window outlines with their ids on the clear colour, no window
  contents; the ids are drawn with simple built-in digits (no font
  dependency). Full contents only with `SASH_DEBUG_SCREENSHOTS=full`,
  with a startup banner warning and a docs/DEBUG.md warning. The tests
  prove the default bundle has no window contents and that typed text
  is in no file of it, pictures included.
- Hotkey: mod+F11 (Super on DRM, Alt nested) marks a bug and writes a
  bundle. Each press is logged, with where the bundle went, or why
  writing it failed (owner, M9d). It clashes with no keybind (a test checks the table) and is
  never forwarded to clients. Not a keybind-table row: it exists only in
  builds with the feature.
- A 60-second in-memory ring buffer; nothing is written until the
  hotkey, unless `SASH_DEBUG_RECORD_SESSION=1` (then everything is
  written as it happens).
- Retention: bundles older than 7 days are deleted at startup.
- Cursor path (owner, after m9c; recording only, no behaviour change):
  on DRM, a `cursor_path` event each time the way the cursor is drawn
  changes (hardware cursor plane, or composited into the frame), and per
  second the frames with the cursor on the plane, the frames with it
  composited, and the frame requests caused by pointer motion.
- docs/DEBUG.md describes it; docs/v1.md has the gate "debug recording
  removed or proven compiled out"; tools/check-release.sh fails if any
  of it is in the release binary.
- Replay (owner, after stage C run 1): a bundle's pointer, keybind and
  layout events are replayed in the headless test harness with stand-in
  windows, and the layout snapshots are compared with the bundle's.
  Runs through the test harness (`tools/replay.sh <bundle>`, a debug
  test build), not as a sash-wm flag: the stand-in clients use the
  test-only Wayland client library. Bundles from real hardware become
  regression tests (fixtures with no typed text).
- Replay harness (owner, M9d; test code only): the stand-ins read their
  events while the replay runs; a replay has a longer timeout than
  other harness tests; the replay's own recorder is not limited to
  60 s. A fixture from real hardware keeps only the event kinds the
  replay uses, up to the last matching snapshot, downsampled (the last
  pointer position before each button, key or window event, plus every
  25th motion during a drag), with no typed keys and no device names;
  under 200 KB and a test time under 10 s. The full bundle is never
  copied into the repository. A test checks every real-hardware
  fixture: only those event kinds, only modifier keys, no app ids,
  titles or device names (owner, M9e).

## Keybinds

- Until M6 there is one minimal hardcoded keybind table; M6 replaces it
  with the full default table.
- The modifier is one constant: Alt when nested (the host captures
  Super), Super on DRM.
- Keys that trigger a keybind are not forwarded to clients.
- mod+Return opens the Terminal in every build (owner, 2026-12-26; see
  "Terminal"), superseding "spawn foot, debug builds only".
- From M6 there is one data table (chord, action, description, modifier
  set) in one module; docs/keybinds.md is generated from it and a test
  fails if it is out of date or if two chords collide. No action is added
  without asking.
- Every mouse action has a keybind. The table lives in
  sash-wm/src/keybinds.rs; docs/keybinds.md lists it. Pointer rows:
  mod+left-drag move, mod+right-drag resize, plain click focus and raise
  (delivered). Shift is ignored when matching pointer rows, because
  Shift held at the end of a drag floats a dragged tile instead of
  tiling it (it once turned edge snapping off, removed 2026-12-13).

## linux-dmabuf and cursor-shape (M8)

- Investigate first (docs-only commit, report), then build.
- zwp_linux_dmabuf_v1 at the highest version Smithay 0.7.0 supports,
  with feedback derived from what the renderer can import. Only formats
  and modifiers verified to import are advertised.
- A client buffer is imported when it is attached. Failures give the
  zwp_linux_buffer_params_v1 protocol errors or the failed event, as the
  protocol says; never a panic. Limits (planes, size) are constants,
  listed in docs/plan.md.
- dmabuf buffers render through the same paths as shm buffers: tile
  clipping, floating, popups and snap previews all still work.
- Frame callbacks and buffer release follow the protocol: a buffer is
  released when it is no longer used for presentation.
- wp_cursor_shape_manager_v1 is implemented. In the nested backend the
  shape is applied to the host window's cursor through winit. Client
  cursor surfaces keep working. Cursor position and visibility rules
  stay as they are. No settings.
- No explicit sync (wp_linux_drm_syncobj_v1) without the owner's
  approval after the investigation.
- M9 (DRM/KMS) is planned in docs only during M8; no M9 code.
- Investigation: docs/m8-investigation.md. M9 plan: docs/m9-plan.md.
- Owner decisions (M8):
  - Client cursor surfaces (wl_pointer.set_cursor) are drawn by sash-wm
    at the pointer, hotspot respected, with the host cursor hidden while
    one is set; named shapes (cursor-shape) go to the host cursor through
    winit; the hidden state hides it. The DRM backend reuses this.
  - "Verified to import": the formats and modifiers EGL reports as
    importable, after a startup self-test (a GL texture exported as a
    dmabuf and imported back). If the self-test fails, no dmabuf global.
  - Limits: 4 planes (Smithay's MAX_PLANES), at most 16384 x 16384.
- Owner decisions (M8 review):
  - The cursor resets to the arrow when the pointer moves to another
    surface (or off every surface), until that client sets its own.
  - Explicit sync is decided at the first bare-metal run (M9 stage C);
    not built before. Superseded (owner, 2026-12-17): built, see "Explicit sync".

## Quarter snapping (M8.1)

- Direct chords, from any state (tiled, floating, snapped): mod+Y
  top-left quarter, mod+U top-right, mod+B bottom-left, mod+N
  bottom-right. A fullscreen window ignores them. Checked against every
  existing chord first; a clash stops the work and goes to the owner.
- A chord on a tiled window floats it first, then snaps it, and
  remembers the pre-snap rectangle as the other snaps do. The chord of
  the quarter the window is already in does nothing. The mod+arrow
  transitions stay exactly as they are.
- Snap zones stay data; the closed settings list does not change. The
  four chords are rows of the keybind table, so docs/keybinds.md and its
  stale-doc and duplicate-chord tests cover them.

## DRM/KMS backend, M9 stages A and B

- Stages: A (host, read-only probe), B (VM only), C (first run on the
  real machine, by the owner's checklist docs/m9-stage-c.md). Stage C is
  not started without the owner.
- Stage A: a probe in tools/ lists DRM devices, connectors, modes (and
  the preferred one), planes and plane formats with queries only. It
  never takes DRM master, sets a mode or touches Hyprland's session. If
  it needs sudo or a group change, stop and ask.
- Stage B runs only in a VM (QEMU/KVM, virtio-gpu, minimal Debian 13
  guest); nothing runs on the real display. Ask before downloading an
  image (state its size) or installing anything with sudo. The guest
  runs the release binary built in the debian:trixie container.
- Backend: Smithay's DRM/KMS path with its documented features; every
  new crate and system package (host and trixie) is listed and approved
  by the owner first. Pieces: libseat session (logind or seatd), udev,
  libinput, GBM/EGL, atomic modesetting on one connector at its
  preferred mode (no settings), page-flip pacing (render after the
  previous flip completes, frame callbacks at presentation),
  presentation-time, the cursor on the hardware plane with a software
  fallback, VT switching through the session's pause and resume (stop
  rendering and release the device on pause; restore everything on
  resume).
- The modifier constant is Super on DRM.
- Safety: mod+Shift+E quits; Ctrl+Alt+F1..F12 are handled by the session
  layer before anything else, so the keyboard can never be trapped. A
  debug-only `--exit-after <seconds>` flag is an extra watchdog. Errors
  at startup restore the display and exit with a message; no panic may
  leave the device held.
- Hotplug of other monitors and GPUs is out of scope. The connector in
  use (owner, after M9 stage B): on every udev change event of the DRM
  device it is re-probed. Disconnected (cable pulled, or a monitor that
  drops hotplug when powered off): rendering and frame callbacks stop;
  windows, layout and the output stay; client requests are served.
  Connected again: the CRTC is cleared and a full modeset is committed
  at the previous mode if the display still offers it; otherwise the
  mode-selection rule picks one on that connector (confirmed by the
  owner after M9 stage B). A resolution change goes through the normal
  output-resize path (floating windows re-clamped). Then the whole
  output is redrawn. Never a panic. Stage C tests a monitor power
  off/on and a cable pull; the VM test confirms that a udev event
  arrives.
- Backend selection (owner, after M9 stage B): winit when WAYLAND_DISPLAY
  or DISPLAY is set; DRM only when XDG_SESSION_ID, XDG_SEAT and
  XDG_VTNR are all set (a local console session); otherwise exit with
  "DRM needs a local console session; this looks like a remote login".
  Empty values count as unset. `--backend winit|drm` overrides.
- Unpaced flips (owner, after M9 stage B): when page flips complete
  without vblank pacing (two flips completing less than half a refresh
  period apart, as on virtio-gpu), rendering is capped at the output's
  nominal refresh rate by a fixed schedule (owner, after M9b): each
  frame has a slot one refresh period after the previous slot, counted
  from the start of rendering (not its end); a frame that starts late
  but within the next period takes that slot, so lateness does not add
  up; after an idle gap the schedule restarts. With vblank pacing
  nothing changes.
- Pacing classification (owner, after stage C run 1): the first flip
  after a modeset or a resume is not used; the output becomes unpaced
  after 3 consecutive flip intervals under half a period (longer gaps
  are idle and reset nothing). Unpaced stays until the next modeset or
  resume, when the classification starts over as paced: while the cap
  is on, the cap itself spaces the flips, so they cannot show pacing
  (a "paced again after normal intervals" rule oscillated in the tests).
  Every change is logged. Tested with the owner's real NVIDIA flip
  times.
- Pointer frames (owner, after stage C run 1): when the cursor sash-wm
  draws (the arrow on DRM, a client cursor surface anywhere) has to
  move, a frame is requested, at most one per refresh period (merged
  until the next frame starts); no motion, no frame. The hardware
  cursor plane is moved through that frame (only the cursor plane
  changes, nothing else is rendered again) when the driver gives a
  cursor plane; otherwise the arrow is composited.
- Edge frames (owner, M9d): a pointer motion requests a frame only
  when the final, clamped pointer position changed or the cursor image
  changed. This holds during drags too: a motion that leaves the
  clamped position where it was (the pointer pinned at a screen edge)
  changes nothing and requests no frame.
- Connector re-check after udev events (owner, M9d): udev change events
  of the DRM device are merged: the first one arms a 200 ms window
  (constant), and one re-check runs when it ends, whatever more events
  arrive inside it. On resume, libinput is restored before any
  re-check runs (a re-check pending at resume runs only after the input
  devices are back). The re-check itself, a forced probe of the
  connector, and the hotplug behaviour it drives are unchanged.
  Skipping the re-check when an event does not concern our connector
  is not possible with Smithay 0.7's udev events (they carry only the
  device number); open, for the owner.
- Resume timing points (owner, M9e; recording and debug log only, no
  behaviour change): `resume_step` events and debug lines for the
  resume start, each resume step (activate, state reset, libinput
  restored, redraw) with its duration, the first frame start, its draw
  and commit times (the first modeset), the first flip, the first
  input event, and every connector re-check with its duration; each
  with the time since the resume began, so resume-to-first-frame splits
  into its parts.
- Page flips refused around a pause (owner, M9d): a frame whose commit
  fails with "Permission denied" (DRM master already gone while the
  session is pausing) is an expected race: logged at debug level and
  counted; the count is logged with the next session pause or resume.
- Mode selection (owner, after M9 stage B), no setting:
  1. Interlaced modes are ignored.
  2. Native resolution: if the physical size is known, the largest
     mode (by pixel count) whose aspect ratio is within 5% of the
     panel's physical aspect ratio. Physical size unknown: 0x0 mm, or
     the placeholder sizes 160x90 mm and 16x9 (cm values); then, and
     when no mode matches, the preferred mode's resolution, else the
     largest.
  3. At that resolution the highest exact refresh rate (pixel clock /
     (htotal x vtotal)); ties: the kernel's order.
  4. Validation before anything is committed: each candidate is tested
     with an atomic TEST_ONLY commit (allow-modeset). Candidates in
     order: the selected mode, the same resolution at the next lower
     refresh rates, then the next lower resolutions of the same aspect
     (within 5%), each from its highest refresh down. Every candidate
     and the reason it was rejected is logged. If none passes, sash-wm
     exits with a message and the display is left untouched (the device
     is opened without disabling outputs; they are turned off only
     after a mode passed).
  5. Debug builds only: `--mode WxH@R` picks that mode (still
     validated; refused if not offered). Not compiled into release
     builds; tools/check-release.sh proves it.
  6. Debug builds only (owner, after M9b), fault injection for the
     validation: SASH_DEBUG_REJECT_MODES="WxH@R,..." makes the test
     commit of those modes fail; SASH_DEBUG_REJECT_ALL_MODES=1 makes
     every one fail. Not compiled into release builds;
     tools/check-release.sh proves it. The VM scenario covers the
     fallback chain and the all-rejected exit (no commit, console
     untouched).
- Variable refresh rate stays off in M9 (roadmap).
- Stage C is run by the owner, never by Claude: tools/stage-c.sh (the
  timeout wrapper, a fsynced log in ~/.cache/sash/stage-c/, the escape
  instructions printed first) and docs/m9-stage-c.md. Nothing runs on
  the real display. Run 1 uses `--mode 5120x1440@60`, the next runs the
  selected mode. SECONDS 0 runs with no watchdog (no `timeout`, no
  `--exit-after`) until Super+Shift+E (owner, 2026-12-15).
- The VM (owner, after M9 stage B): its image, guest disk, packages and
  test downloads live in ~/.cache/sash/vm, each download checked
  against a checksum. Nothing in tools/ depends on the scratchpad.
- Owner approvals (M9 stage B): Smithay features backend_drm,
  backend_gbm, backend_libinput, backend_udev, backend_session_libseat and
  their crates (drm, drm-ffi, drm-sys, gbm, gbm-sys, input, input-sys,
  libseat, libseat-sys, udev, libudev-sys, io-lifetimes, bytemuck_derive,
  a second linux-raw-sys); trixie build packages libseat-dev,
  libinput-dev, libudev-dev, libgbm-dev. The VM: the Debian 13 nocloud
  cloud image (407 MB) run with QEMU/KVM as the owner's user (no sudo, no
  libvirt, no window on the real display), and about 150 MB of runtime
  packages installed by apt inside the guest.

## Clipboard and drag and drop (M10)

- The `wl_data_device_manager` stub is replaced by a real implementation
  (version 3): clipboard selection between clients, and drag and drop
  with a drag icon, MIME lists, copy/move/ask actions, finish and cancel.
  sash-wm implements wl_data_device_manager, wl_data_source,
  wl_data_device and wl_data_offer itself: Smithay 0.7's data device has
  no hook for the limits below. Smithay's seat, pointer grabs and
  surface roles are used. The originality rule applies.
- Selection: only the client with keyboard focus can set or clear it (a
  request from any other client is ignored). It is offered only to the
  client with keyboard focus: when keyboard focus moves to a client, that
  client gets the current selection (a new offer, or none); a client
  without keyboard focus gets no selection offer, and a receive request
  on any offer from a client without keyboard focus is refused (the fd
  is closed at once). No client can read the clipboard otherwise.
- The selection survives its source losing focus. It ends when replaced
  or cleared. When its source is destroyed or its client disconnects (or
  the X11 owner goes away), its complete kept copy takes its place in the
  same step; with none, the focused client is told there is no selection.
- Transfers go through client pipes: a receive request's fd is passed to
  the source client's send event and sash-wm closes its copy. sash-wm
  never blocks on a payload. The one exception is the clipboard keeper
  (owner, 2026-12-20; "Clipboard keeping"): it reads one type of each
  selection eagerly and serves it after the source has gone, through
  non-blocking pipes with caps and deadlines.
- Limits (constants, owner, M10). Beyond a limit the excess is ignored
  and logged at debug level; no client is disconnected for it:
  - 32 MIME types per source; a MIME string of at most 256 bytes; at
    most 4096 bytes of MIME names per source;
  - 16 live offers per client: a client holding 16 offers gets no new
    ones (selection or drag) until it destroys some;
  - 16 receive requests per offer per second (sliding window); beyond
    that the fd is closed at once (the reader sees end of file) and the
    refusal is counted.
- No data-control (owner, M10, a deliberate privacy decision):
  wlr-data-control, ext-data-control and every other clipboard-manager
  protocol are not implemented, because any client holding one can read
  everything that is copied. The owner decides later.
- No primary selection (zwp_primary_selection_device_manager_v1, middle-
  click paste) for now (owner, M10); pros and cons in docs/plan.md.
- Drag and drop starts only with a start_drag whose serial is the one
  of the pointer button press that began the current implicit grab, and
  only from the client that got that press. Any other start_drag is
  ignored, as the protocol allows. (A touch down will count the same
  once sash-wm handles touch input; it has none yet.)
- A source used again (set_selection or start_drag) is accepted: the
  protocol only says used_source "may" be sent, and Firefox sets the
  same source again (found in the M10 by-hand run; sending it crashed
  Firefox). set_actions after a source was used stays an error.
- Drag icon: a surface with the dnd_icon role (another role gives the
  protocol's role error). Drawn above every window, popup and overlay
  (the snap preview included), at the pointer plus its offset (the
  hotspot, kept up to date from its attach and offset requests), for
  shm and dmabuf buffers. It never takes pointer focus and is never hit
  by hit-testing.
- During a drag: the target is found by the normal hit-testing (windows
  and popups); the target gets enter, motion and leave with an offer
  listing the source's MIME types (the limits apply). Actions follow the
  protocol: the action is chosen from the source's actions and the
  target's accepted actions and preference (copy, move, ask). A drop on
  a target that accepted a MIME type and an action is a drop (the source
  is told dropped, then finished when the target finishes); a drop on
  nothing or on a target that accepted nothing is a cancel. At an output
  edge (the pointer pinned there) the surface under the pointer decides,
  as anywhere else. Escape cancels (the key is not delivered). A keybind that
  changes focus (focus moves, mod+Tab, close, swap, quit) cancels the
  drag first. A mod+drag cannot start during a drag and a drag cannot
  start during a mod+drag (no press reached a client). A source or
  target that disconnects mid-drag ends it cleanly on the other side.
- Nested winit backend: no bridge to the host's clipboard (known
  limit). Copy and paste work between sash-wm's own clients only.
- Debug recorder (owner, M10): `selection_set`, `selection_cleared`,
  `dnd_start`, `dnd_drop` and `dnd_cancel` events with window ids and
  the action only; `selection_kept` and `selection_not_kept` with a
  reason word only (owner, 2026-12-20); never MIME names, sizes or payloads. A test puts a
  marker in a copied payload and in a MIME name and proves it is in no
  bundle file, screenshots and log included.
- VM scenario: copy and paste between two clients on DRM with
  wl-clipboard installed in the guest by apt (owner, M10).
- Confirmed by the owner after M10: 256 bytes per MIME name and 4096
  bytes of names per source; close, swap and quit cancel a drag like the
  focus keybinds; a reused source is accepted. The used_source change
  was made together with the code (commit 78558ed), from the by-hand
  run, not in a rules commit first.

## Clipboard keeping (owner, 2026-12-20)

- docs/clipboard-investigation.md option a, all 8 answers as recommended. At set_selection
  sash-wm reads one type: `text/plain;charset=utf-8`, `text/plain`, `UTF8_STRING` (first
  offered), else only with no text one of `image/png`, `image/jpeg`, `image/webp`,
  `image/gif`, `image/bmp`. Never: a source offering `x-kde-passwordManagerHint` (presence
  only), file lists (`text/uri-list`, `x-special/gnome-copied-files`), rich text, TIFF, SVG.
- Caps: text 4 MiB, images 32 MiB (over keeps nothing). Read and serve deadlines 5 s; 64 KiB
  per wake-up; one read at a time (a new copy cancels it); 16 copy-time reads per client per
  second; 4 serves at once. The main loop never waits: non-blocking pipes on calloop; a
  partial, over-cap, timed-out read, or one whose source died, keeps nothing.
- Readers keep the M10 rules; kept while locked, offered to nobody. X11 copies kept through
  the bridge's pipe; a kept copy is announced to X11 only while an X11 window has the
  keyboard.
- Memory only (an anonymous mapping marked MADV_DONTDUMP), zeroed when dropped (a paste
  still being written holds it at most 5 s); never on disk; no setting; no history.
- Known limits: no mlock; an X11 owner clearing on purpose counts as gone; rich text, file
  lists and copies over the caps end with their app.

## Cursor themes, xdg-decoration (M11): investigate and propose first

- M11 is an investigation: report tables and short notes in
  docs/m11-investigation.md, a summary in docs/plan.md, then STOP and
  ask. No implementation. M12 is not started.
- A. Cursor themes: what Smithay 0.7 and the xcursor crate give; which
  default theme can ship (licence, size, hi-dpi variants, what Debian 13
  packages); how cursor-shape names map to theme files; loading cost and
  caching; the fallback without a theme; scaling at 5120x1440. The theme
  is fixed: no new setting. XCURSOR_THEME and XCURSOR_SIZE in debug
  builds only, and only if the owner agrees.
- B. xdg-decoration: options (always client-side; server-side title
  bars everywhere; server-side only for floating windows that ask or
  draw none; a different split for sash-ui apps), with pros, cons and a
  recommendation, against the UI rules, hit-testing and resize edges,
  snapping, fullscreen, tiled windows, the 64 px visibility rule, drawing
  cost, the title bar's content, and the window-menu and maximize
  requests clients send today.
- C. How A and B change the M12 layer-shell plan.
- Also after M10 (investigate only, no fix): the nested window stops
  drawing once Firefox runs and does not recover; what is lost, how,
  whether other GL clients trigger it, what the nested and DRM backends
  do with a lost context, and a proposed recovery rule.
- Investigation accepted by the owner; M11 is split into M11a (cursor
  themes, renderer recovery: built) and M11b (decorations: rules only
  until the owner starts it). M12 is not started.

## Cursor themes (M11a, owner)

- The theme is Adwaita, loaded from /usr/share/icons only (no other
  directory: not ~/.icons, not XCURSOR_PATH), at the constant size 24.
  No setting. Debian: the trixie package adwaita-icon-theme ships
  /usr/share/icons/Adwaita/cursors; it goes into the .deb's Depends.
- xcursor 0.3.11 is a direct dependency (MIT, already in the tree
  through Smithay), checked by cargo deny.
- A cursor-shape name is looked up as its CSS name, then its old X11
  names (cursor-icon's alternatives), then the theme's default shape,
  then the built-in arrow. No theme found: the built-in arrow for every
  shape. Inherits are followed within /usr/share/icons only, depth
  limited, loops refused.
- Theme files are read with limits (constants): a maximum file size; an
  image larger than the cursor limit, of zero size or truncated is
  skipped. A broken file never stops sash-wm: the shape falls back.
- Loading: the default shape at startup, every other shape on first use,
  cached for the session per shape and size.
- Debug builds only: XCURSOR_THEME and XCURSOR_SIZE choose another theme
  and size (still from /usr/share/icons). Not compiled into release
  builds; tools/check-release.sh proves it.
- Animated shapes (wait, progress): frames are requested only while an
  animated shape is shown, at the theme's frame delays. A static cursor
  and a still pointer still give 0 frames.
- On DRM the themed image goes to the hardware cursor plane when it fits
  the plane (NVIDIA 256x256, the VM 64x64), else it is composited.
  Nested, named shapes still go to the host's cursor through winit (M8);
  client cursor surfaces are unchanged.

## Renderer recovery (M11a, owner)

- A frame that fails to render, swap or flip is retried on a timer with
  backoff: 0.5 s, then 1 s, then 2 s (constants), never by waiting for a
  frame callback. After 3 consecutive failures, or one "context lost",
  the renderer is rebuilt once: a new EGL context and renderer on the
  same display (nested: the same window; DRM: the compositor's buffers
  are reset), then a full redraw; every window's current buffer (shm and
  dmabuf) and the cursor are imported again without any help from the
  clients. If the rebuild fails, or frames fail again after it, sash-wm
  gives up and exits cleanly with a message (DRM: the console restored,
  as for every exit). A frame that succeeds ends the episode; the next
  failure starts the schedule again with one rebuild allowed.
- Rebuild cap (owner, after M11a): more than 3 renderer rebuilds within
  60 s (a rolling count, kept across episodes) is a clean exit too
  (DRM: the console restored).
- Flip watchdog: frames requested but no page flip (DRM) or
  presentation (nested) for 2 s (constant) counts as one failure. Never
  while the session is paused or switched away, the output is hidden or
  not presenting, or the connector is off.
- Every step (failure, retry, rebuild, give-up, watchdog) is logged and
  recorded (recorder events, no data).
- Debug builds only, fault injection (the SASH_DEBUG_ family):
  SASH_DEBUG_FAIL_SWAPS=N fails the next N swaps;
  SASH_DEBUG_CONTEXT_LOST=K reports "context lost" at frame K;
  SASH_DEBUG_STOP_FLIPS=K stops page flips after frame K. Not compiled
  into release builds; tools/check-release.sh proves it.
- Item 3, the nested Firefox reproduction (owner, M11a only): a nested
  sash-wm window on Hyprland is allowed for this one investigation:
  Firefox only through start_firefox on about:blank (no network, crash
  reporter off, throwaway profile), at most 6 attempts, timeouts and
  kills by recorded PIDs only, keys sent only to the nested window, none
  of the owner's other windows touched, focused, resized or moved,
  Hyprland debug logging off, no screenshots except outline captures
  from sash-wm's own offscreen path (looked at before keeping). The
  owner is told before the runs start. "Nothing on the real display"
  holds for everything else, the DRM backend included.
- The VM guest gets adwaita-icon-theme (trixie, apt in the guest; owner
  after M11a: about 0.5 MB, at most 5.5 MB with its dependencies) so the
  VM scenario checks the theme path, not only the fallback.
- tools/stage-c.sh --firefox (owner, after M11a): starts Firefox only
  through start_firefox (throwaway profile, about:blank, no network,
  crash reporter and telemetry off, only recorded PIDs killed), under
  the same timeout and logging. The owner runs it on the real display.

## Decorations (M11b, owner)

- xdg-decoration: every client that negotiates it is answered
  server_side, also when it asks for client_side (recorded in the log and
  by the recorder).
- Floating windows (also snapped and top-zone maximized): a 32 px bar
  plus a 1 px border. Tiled windows: the 1 px border only, no bar.
  Fullscreen: neither. Clients that do not negotiate keep their own
  decorations and get no bar, but get the 1 px border.
- Bar and border belong to the window's OUTER rectangle. Snap zones,
  tiling coverage and every earlier invariant apply to outer
  rectangles; the client gets outer minus bar minus borders. The
  top-edge rule applies to the outer rectangle.
- The bar has buttons only, no title text (no font dependency; glyphs
  are drawn from simple shapes). Buttons on the LEFT (a constant), in
  the order close, maximize. Close does what mod+C does (mod+Q until the owner moved it, 2026-12-15); maximize
  toggles the top-zone snap. No minimize, no menu, no double-click
  action. A left-drag on the bar moves the window like mod+left-drag
  (snapping and zones included).
- Superseded (owner, M18b): colours, the bar (34 px), buttons, glyphs,
  hover squares and the title ("Theme, decorations and focus (M18b,
  owner)").
- Colours (dark values until the appearance setting exists): bar fill
  #2C2C2E; border focused #0A84FF, unfocused #3A3A3C; glyphs focused
  #FFFFFF at 92% alpha, unfocused #FFFFFF at 35% alpha; hover background
  close #FF453A, maximize #3A3A3C. Hover also changes the button's shape
  or fill, never colour only; focus is shown by border and glyph
  brightness together.
- Constants: bar height 32 px, border 1 px, button hit area 32x32,
  glyph about 12 px, resize zones 6 px wide inside the border and 16x16
  px at the corners, clamped to the output. Superseded (owner, M18c):
  zones 8 px, corners 21 x 21.
- Where a button's 32x32 area overlaps a resize zone or corner, the
  button wins (owner, M11b): the zones apply only outside the buttons.
- A button acts on release, only if the pointer is still over it; any
  press on the bar focuses and raises its window like a plain click.
  While a window is maximized its maximize glyph shows "restore" (two
  overlapping squares).
- Resize zones show the matching resize cursor (Adwaita names, through
  the cursor machinery) and start the normal resize. On floating windows
  (also snapped and maximized) that is the floating resize; on tiled
  windows (owner, M11b) a zone moves the split on that side like
  mod+right-drag on that edge or corner, and edges on the output
  boundary have no zone. Every mouse action has an existing keybind;
  docs/keybinds.md says so (pointer rows of the keybind table).
- Pointer events over the bar, border, buttons and zones never reach
  the client (it gets a pointer leave when the pointer moves onto them).
  Popups, subsurfaces, drag icons and the clipboard focus rules are
  unchanged.
- A window changing between tiled, floating, snapped and fullscreen gets
  its decoration mode and its new size in one configure batch.
- Debug outline screenshots show the bar band and the border as
  outlines; still no window contents.
- Superseded in part (owner, after the design phase): every edge has the
  hairline border, screen edges too; whether their resize zones return
  is an open question ("Window manager requirements").
- Output edges (owner, after M11b): windows the layout places on the
  output boundary (tiles, snapped and maximized windows) have no border
  and no resize zone on their edges that lie on the boundary; interior
  edges keep both. The edge pixels belong to the client. A plain
  floating window keeps all four borders wherever it is (its client
  size never changes by moving it). The snap triggers (8 px bands,
  64 px corners) are measured from the true output edge, unchanged; a
  test proves it.
- Known UX question (owner, after M11b): maximize, then restore, from a
  snapped half returns to the pre-snap rectangle, not to the half. Kept
  for now.
- sash-ui apps will draw the shared chrome themselves later (option 4);
  until a native Sash protocol tells them apart, every negotiating
  client is server-side.

## Layer-shell, trust, text stack (M12): investigate and propose first

- M12 is an investigation (owner, after M11b): report tables and short
  notes with sources in docs/m12-investigation.md and a summary in
  docs/plan.md, then STOP and ask. No code. M13 is not started.
- A. wlr-layer-shell: what Smithay 0.7 supports and what sash-wm must
  build (layers, anchors, margins, exclusive zones, keyboard
  interactivity none/exclusive/on-demand, layer popups, namespaces,
  output assignment); how the usable area feeds tiling coverage,
  maximize, snapping, the 64 px rule and the top-edge rule, and how the
  coverage invariants change; ordering against windows, bars, popups,
  drag icons and fullscreen; keyboard focus between layer surfaces and
  windows.
- B. Trust and privacy: a trust model for layer-shell (layers,
  exclusive keyboard focus) and later ext-session-lock, screen capture,
  idle-inhibit, virtual keyboard and input injection; a table with pros,
  cons and a recommendation. No new setting.
- C. The shared text stack in sash-ui (font loading, shaping and
  fallback, glyph atlas, rasterisation, hinting, scaling; bidi and IME
  as known limits); whether sash-wm can use sash-ui without becoming
  its own client; crate boundaries, licences, binary size, frame time.
- D. A milestone plan: layer-shell, the text stack, window titles in
  bars, then a minimal dock and launcher as the first layer-shell
  clients; smallest steps and what is deliberately left out.

## Trust and spawning (M13a, owner)

- Privileged protocols: layer-shell, session lock, virtual keyboard,
  input method, screen capture. They are advertised only to clients
  sash-wm started itself on a socket it created (passed as
  WAYLAND_SOCKET). The proof is the socket, never a process id, path,
  name or namespace. Every other client does not see those globals, and
  binding one by guessing its name fails (a protocol error for that
  client only; the server carries on).
- A started client's children do not inherit privilege: a child that
  connects through the public socket is a normal client. The privilege
  ends when the connection closes; a restarted client gets a new
  privileged socket from sash-wm.
- Idle-inhibit stays open to every client.
- Recorded cost: no third-party bars, launchers or wallpaper tools.
- The spawner lives inside sash-wm. It logs the program, the pid, and
  when a privileged connection opens and closes; the recorder records the
  same with no arguments or environment.
- M13a builds the mechanism only, with a test-only stand-in privileged
  protocol (compiled only into tests, never into a release build;
  tools/check-release.sh proves it). No real privileged protocol yet.
- Open questions (owner, docs/plan.md, no building): how screen sharing
  (xdg-desktop-portal), input methods (IME) and on-screen keyboards get
  a privileged path.
- Privilege belongs to the connection's file descriptor and to whoever
  holds it (owner, after M13a). Only trusted code is ever spawned. The
  programs sash-wm may start are a fixed list of absolute paths owned by
  root, compiled in; never looked up in PATH, never taken from the
  environment (applies from M16, when the first program is added).
  docs/trust.md says so.
- Received descriptors (owner, after M13a): sash-wm never turns a
  descriptor it receives in a request into a connection. A test passes a
  privileged client's own connection descriptor to requests that take an
  fd and proves no new connection appears.
- Resource limits (owner, after M13a), constants, each one logged when
  hit: open connections on the public socket (beyond it a new connection
  is refused); global binds per connection (beyond it the client is
  disconnected with a protocol error); the per-client buffer of events
  not yet read (a client that never reads is cut off when it fills).
  Tests: thousands of connections and binds, and a client that never
  reads, neither stall the compositor nor grow memory without bound.
  The values are listed in docs/plan.md.
- Superseded in part (owner, 2026-12-17): the unread-event buffer is 1 MiB per client
  (was wayland-backend's 4096 bytes): at 4096 a client busy for ~50 ms under the
  owner's 8000 Hz mouse was cut off (apps "not opening", the shell's white flash). A
  client that never reads is still cut off. A cut-off is logged with who it was
  (program and pid, or "app" and pid), the bytes it left unread and the kinds of events
  sent to it (counts only); more than 10 000 events a second to one client is logged
  (at most once a minute). The shell logs a main-loop dispatch over 500 ms with its
  phase, and its stderr goes to sash-wm's stdout (the session log).

- A launched or autostarted app inherits no descriptor but stdin, stdout and stderr
  (sash-ui marks the rest close-on-exec), and sash-wm cuts a privileged program's
  connection when its process exits, even if another process still holds the
  descriptor (owner, 2026-12-17: an autostarted app held the shell's connection, so the
  shell was never restarted after an update).

## Layer-shell (owner, after M12; built in M13b)

- Usable area: the output minus the exclusive zones. Tiles, snap zones,
  maximize, the 64 px rule and the top-edge rule use the usable area;
  fullscreen uses the whole output; the snap triggers stay at the true
  screen edge.
- Borders: only true output-boundary edges lose the border; an edge
  that touches a panel keeps it. A tiled window's edge against a panel
  has no resize zone; a floating window's has.
- Keybinds: the global ones (VT switch, quit, the debug hotkey) always
  work. Window-targeting keybinds (every other action) do nothing while a
  layer surface with exclusive keyboard interactivity is open.
- Reserved space: at most half the output per axis, and the usable area
  never below 640x360; a reservation that would break either is ignored
  and logged.
- Rule for later (session lock): while the session is locked, every
  compositor keybind is disabled except what logind handles (VT switch).
- M13b (owner, after M13a): zwlr_layer_shell_v1 is a privileged global
  (visible only to spawned clients). Three steps, each with a report and
  a STOP; the owner is asked before the next step:
  1. sash-wm's own arranger, pure code with no Smithay types: anchors,
     margins, size and exclusive zones per the protocol (corner,
     two-parallel-edge and all-edge anchors reserve nothing; sizes never
     negative); the usable area with the cap; the stacking order. Unit
     and property tests only, no clients: random panels never break the
     cap, the usable area never goes negative, the order is stable.
  2. The usable area wired into tiling coverage, snap zones, maximize,
     the 64 px rule, the top-edge rule and the border rules above.
     Property tests: every earlier invariant with random panels
     appearing, changing and disappearing, including floating windows
     under a new top panel (moved to keep the top edge inside the usable
     area).
  3. The protocol: get_layer_surface, configure and ack, keyboard
     interactivity (none, on_demand, exclusive) with the keybind rule
     above, input regions, layer popups, namespaces, output assignment,
     destruction while mapped, invalid size or anchor (protocol errors),
     a client disconnecting mid-frame. A small test-only privileged
     client (wayland-client, test builds only, never in a release
     binary). Tests: each mode, two exclusive surfaces, a panel appearing
     under a floating window, an exclusive surface closing while a
     keybind is pressed. The recorder logs layer events with namespaces,
     never content. Standard checks after step 3; tag m13b after step 3
     only. M14 is not started.
- Stacking, bottom to top (owner, after M13a): background layer, bottom
  layer, windows (tiled, their popups, floating and maximized windows,
  the snap preview, as today), top layer, a fullscreen window (with its
  backdrop and popups), overlay layer; popups of a layer surface directly
  above their layer; the drag icon, then the cursor, on top of all.
- Reservation order (owner, after M13a): exclusive zones are applied in
  the order the surfaces were mapped; one that would break the cap is
  ignored and logged, so a panel already there never moves because a
  new one arrived.
- Protocol reading (owner, after M13b step 1): "The exclusive zone
  includes the margin" (wlr-layer-shell-unstable-v1, version 5,
  set_margin): a surface reserves exactly its exclusive zone. First-party
  panels set their exclusive zone to their visible size plus their
  margin (docs/plan.md).
- Step 2 (owner, after M13b step 1), as briefed, plus:
  1. A floating window moved to keep its top edge inside a new top
     panel's usable area is not moved back when the panel goes away
     (recorded behaviour).
  2. Snapped and top-zone (maximized) windows are recomputed from the
     usable area whenever it changes. Fullscreen still uses the whole
     output: maximize and fullscreen now differ.
  3. The 64 px rule counts visible pixels inside the usable area.
  4. A panel change in the same frame as an output resize or mode change
     gives one coherent result (one layout update, one configure batch).
     Property tests: random sequences of panels appearing, changing and
     disappearing, together with every earlier operation.
  5. Bars and borders sit inside the usable area; a panel edge keeps its
     border; a tiled window's panel edge has no resize zone; a floating
     window's (also snapped or maximized) has.
  Report with raw test output, then STOP and ask before step 3. No tag.
- Resize zones against the usable-area boundary (owner, after step 2):
  a tiled window, also a maximized one, has NO zone on an edge that lies
  on the usable area's boundary (panel or output): moving that split
  would change hidden tiles. A floating window that is snapped or
  maximized keeps its zone there; a resize from it unsnaps the window
  and keeps its rectangle (it continues from the snapped rectangle).
- Step 3 (owner, after step 2): zwlr_layer_shell_v1 at version 4 (what
  Smithay 0.7 offers), a privileged global (visible only to spawned
  clients), as briefed, plus:
  - The test client exists only in the test build; tools/check-release.sh
    proves no layer-shell test client is in any release binary.
  - Every error case has a test, and only the offending client is
    disconnected: invalid size, invalid anchor, a buffer committed before
    the first ack, a request on a destroyed object, a surface that
    already has a role. Not errors (owner, per the protocol), tested as
    such: a positive exclusive zone on anchors where it does not apply is
    treated as zero (the client stays, nothing is reserved); destroying a
    mapped layer surface or its wl_surface unmaps it, frees its
    reservation, re-lays out the windows and returns keyboard focus.
  - Limits (constants): 16 layer surfaces per client, 32 per output,
    a namespace of at most 128 bytes. Beyond them get_layer_surface is
    refused: the object is created and sent `closed` at once, the client
    stays connected, and the refusal is logged (warn).
  - Frame callbacks follow the existing rule (none while the output is
    not presenting). shm and dmabuf buffers both work.
  - Keyboard interactivity: none never takes the keyboard; on_demand
    takes it on a click into the surface and loses it when a window is
    clicked or focused; exclusive on the top or overlay layer takes it
    when mapped. With several exclusive surfaces the top-most layer
    wins (overlay over top), then the newest within a layer; when it
    closes, the next one by the same rule gets it back, else the window
    that had it. Exclusive on bottom or background behaves like on_demand
    (the protocol allows normal focus there) and blocks no keybind.
    Window-targeting keybinds do nothing while an exclusive top or
    overlay surface holds the keyboard; global ones (VT switch, quit,
    the debug hotkey) work.
  - Popups of layer surfaces (get_popup) use the M7 popup code with the
    layer surface as parent, constrained to the output, drawn directly
    above their layer. Input regions are honoured for pointer
    hit-testing. Output assignment: a null output or sash-wm's one
    output; a surface for an output that is gone is sent `closed`.
  - Debug recorder: layer events (new, map, unmap, closed, refused,
    focus) with the namespace, layer, anchors, size and zone; never
    buffer contents.
  - A test panel with exclusive zone = visible size plus margin proves
    the first-party panel rule end to end.
  - Standard checks after step 3 (both profiles, the recording feature,
    deny, release check, glibc, trixie, VM scenario, fresh clone,
    similarity); push main, tag m13b, STOP. M14 is not started.

## Gaps (M15b, owner)

- Superseded (owner, after the design phase): outer 13 px and inner 8 px
  everywhere, maximize included, no corner rule ("Window manager
  requirements").
- Inner gaps only, no outer gap: the layout's rectangles stay exact (the
  coverage and every earlier invariant are unchanged); each window's
  visible rectangle is inset on every edge that is not on the usable
  area's boundary (panel or output edge): its left and top interior
  edges by floor(gap / 2), its right and bottom interior edges by
  gap - floor(gap / 2), so two neighbours are exactly `gap` apart. A
  visible rectangle is never less than 1 px wide or high.
- Superseded (owner, M18a): SASH_DEBUG_GAP_PX is removed; outer and inner
  gaps have their own debug overrides ("Gaps and geometry (M18a, owner)").
- The gap is a constant, 8 px. Debug builds only: SASH_DEBUG_GAP_PX sets
  it (tools/check-release.sh proves it absent from release builds). No
  setting.
- Tiles and snapped windows follow the rule; a maximized window fills
  the usable area (no interior edge); plain floating and fullscreen
  windows are untouched.
- The visible rectangle is what the window is: its configure size, where
  it and its decorations are drawn, its border, its resize zones (inside
  the visible rectangle) and its hit-testing. A gap belongs to nothing:
  the pointer there is over the background, a click there focuses
  nothing and reaches no client. Rule A (the tile under the pointer for a
  new window) and every layout operation still use the exact layout
  rectangles; replay snapshots record layout rectangles and still match.
- Step 1 (geometry only): the above, with property tests over every
  earlier operation, replay fixtures matching, outline screenshots
  showing the gaps. Report, then STOP before step 2.
- After step 1 (owner):
  1. Floating a tile (drag, float-all, keybind) starts from its visible
     (inset) rectangle, so nothing jumps; tile-all still restores the
     exact tree (tested at gap 8: the identical tree and layout
     rectangles; replay fixtures still match).
  2. The snap preview shows the visible rectangle the window will take
     (inset for halves and quarters, exact for the top zone).
  3. During drags a gap counts as part of the tile it belongs to: a
     drag-and-drop over a gap targets that tile (the position reported to
     its client is clamped to the nearest point of its surface) and a
     drop never lands on nothing because of a gap; snap triggers stay at
     the true output edge.
  5. Corners: a window corner is rounded unless both of its edges lie on
     the usable area's boundary. An open visual question, to judge by eye
     on hardware.

## Rounded corners (M15b step 2, owner)

- A signed-distance shape (a rectangle with per-corner radius) masks the
  window in a shader; the border is drawn from the same shape (one
  continuous 1 px ring, no seams, anti-aliased); the bar, its fills and
  hover squares are clipped by the same shape. Popups, drag icons, the
  cursor and layer surfaces are never clipped.
- Masked: every window that negotiated server-side decorations, floating
  or tiled, with its whole surface tree (subsurfaces too). Windows that
  draw their own decorations and fullscreen windows stay square. Superseded
  (owner, 2026-12-17, "GTK theme"): windows that draw their own decorations are
  rounded and outlined too (X11 ones included); fullscreen stays square.
- Superseded (owner, M18a): the radius is 13 px ("Gaps and geometry
  (M18a, owner)").
- Radius: a constant, 10 px. Debug builds only: SASH_DEBUG_RADIUS_PX
  (tools/check-release.sh proves it absent from release builds). No
  setting. The corner rule above decides which corners are rounded
  (superseded, owner after the design phase: every corner is rounded).
- Hit-testing: a point outside the shape (a cut-off corner) falls
  through to what is below; resize zones at the corners still work
  inside the shape.
- The shape is pure Rust (distance, coverage, the ring), mirrored exactly
  by the GLSL. Goldens come from the CPU reference at scales 1, 1.5 and 2
  (four-corner symmetry, border continuity) and run everywhere; GPU tests
  (ignored without a GPU) render the same scenes through the real
  shaders and must match the reference within a stated tolerance.
- Tests: the corner rule at every output corner and edge with panels,
  gaps, maximized and snapped windows; shm and dmabuf both masked; masks
  kept after a renderer rebuild. Measure render time with 10 windows
  with and without rounding (headless GPU), and report whether the DRM
  path can still scan out fullscreen and ordinary windows without extra
  composition.
- tools/check-all.sh, the VM scenario, trixie and the fresh clone; push
  main, tag m15b, STOP. M16 is not started.

## Shell and sash-ui (M16, owner): investigate and propose first

- After M15b (owner): measure render time with 10 windows with bars,
  rounding on and off, at 5120x1440, 3840x1080 and 1920x1080 (headless
  GPU, release build), p50/p95/p99 against the 4.17 ms budget at
  240 Hz; report, fix nothing. Recorded in docs/plan.md: buffer-
  transformed windows are square (known limit); the corner rule is an
  open visual question for hardware; the DRM scan-out claims come from
  the code and are not verified on hardware.
- M16 is an investigation: tables and short notes with sources in
  docs/m16-investigation.md and a summary in docs/plan.md, then STOP and
  ask. No code in the repository; throwaway crates outside it are fine
  for measurements. M17 is not started.
- Decisions already made (keep):
  - The dock is the only persistent chrome (no top bar). It shows three
    running-states. The tray, clock and workspaces sit in its right zone.
  - The launcher is an overlay in the style of the Windows 11 start
    menu: pinned apps and folders, recent, all apps, and a footer with
    Files, Downloads, Settings and power.
  - Fixed neutral palette: dark #1C1C1E, #2C2C2E, #3A3A3C; light
    #F2F2F7, #FFFFFF, #E5E5EA; text at 92/55/35% alpha; borders at 10%
    alpha. Accent presets (default blue #0A84FF dark, #007AFF light).
  - DM Sans 13 px; weight 500 only for the selected item. Chrome radius
    proportional to the element's size.
  - No GTK or Qt in first-party apps; the UX rules under "UI" hold.
- The report covers:
  - A. sash-ui architecture: crate layout (sash-ui depends on sash-text;
    sash-wm never depends on sash-ui; first-party apps are separate
    binaries); Wayland client plumbing; CPU (tiny-skia into shm) versus
    GPU drawing at 5120x1440 and 240 Hz; damage tracking, memory per
    window, redraw only on change (idle is 0 frames); event loop and
    timers; layout model, theming tokens, animation (the ~180 ms
    animations never delay logical state); the widgets for the dock,
    the launcher and a first Settings page; what is not in v1.
  - B. Accessibility and input methods: AT-SPI through accesskit and
    text-input-v3 on the client side, with a decision: build the hooks
    now, or record them as known limits with a date. Keyboard
    navigation and focus order are a rule from day one; high contrast
    and large text are design constraints.
  - C. Launching and the shell's data: .desktop files, icon themes (the
    licence and Debian packaging of WhiteSur and the alternatives),
    recent files; how the dock and launcher start apps without passing
    privilege on and without a shell; environment hygiene; startup
    notification (xdg-activation); who owns the list of running windows
    (which foreign-toplevel protocol, what sash-wm builds, titles as
    untrusted text); how workspaces fit later.
  - D. The dock's right zone: clock (time zones), tray
    (StatusNotifierItem over D-Bus), notifications daemon, volume and
    network: for each the smallest useful version, the privilege it
    needs and the risks.
  - E. A milestone plan from "sash-ui draws a rectangle and text in a
    layer surface" to "a dock with running apps and a working launcher",
    each step with its tests and exclusions, including the order of the
    icon theme, .desktop parsing, the foreign-toplevel protocol and a
    test panel.

## Shell and sash-ui (M17, owner, after M16)

- M16 accepted. The decisions below are rules; anything they do not
  cover is asked first. The originality and process rules stay.
- Names and restart (owner):
  - sash-shell is the dock and the launcher in one process; sash-settings
    comes later. Display names stay plain.
  - sash-wm restarts sash-shell when it exits, with a backoff and a cap
    (constants, proposed with E6); a recovery keybind starts it again
    (chord proposed with E6; no action is added without asking). How a
    release build opens a terminal while the shell is dead is a
    proposal in docs/plan.md, not built.
  - The fixed list of programs sash-wm may start (Trust and spawning)
    gets, in debug builds only, an environment override for development
    runs; absent from release builds, proven by tools/check-release.sh.
- Drawing (owner): CPU drawing with tiny-skia into wl_shm, limited to
  damage; idle is 0 frames. sash-wm advertises wl_shm ABGR8888
  (tiny-skia's byte order) besides the mandatory formats; tests: shm
  import of it, the rounded-corner shader path with it, dmabuf windows
  mixed in, every existing golden unchanged. GPU drawing is a recorded
  option only.
- Client plumbing (owner): smithay-client-toolkit 0.21.1 behind
  sash-ui's own wrapper (no SCTK type in sash-ui's public API);
  docs/plan.md records its MSRV and maintenance state.
- Accessibility (owner): roles, labels, states and the focus model are
  part of sash-ui from day one. Every interactive widget has an
  accessible name (a test fails otherwise). Full keyboard navigation
  with a defined focus order. The AccessKit adapter: approved, see
  "Accessibility (owner, 2026-12-20)".
- Input methods (owner): no IME in v1 (known limit, decided with the IME
  trust question). Dead keys and compose work in text fields; the test
  comes with the text field.
- Icons (owner): first-party chrome uses Lucide (ISC) or Tabler (MIT),
  recoloured; NOTICE carries the attribution and quotes the licence
  texts. Apps' icons from hicolor; folders and file types from the
  system's Adwaita, loaded at runtime (never bundled); resvg for SVG.
  WhiteSur is dropped as the default; revisited as an optional package
  with the apt repository.
- Launching (owner): the dock starts apps itself: no shell, a clean
  environment, setsid, descriptors closed, signals reset, children
  reaped, Exec field codes per the Desktop Entry spec, xdg-activation
  tokens. A test proves a started app sees no privileged global.
- Running windows (owner): the standard read-only list plus a small
  native Sash protocol for focus, close and state, both privileged. The
  report names the list protocol Smithay 0.7 offers. The native
  protocol's XML lives in the repository, versioned, and its server side
  is fuzzed. Titles are untrusted everywhere.
- D-Bus (owner): zbus comes in a later milestone, after its own
  investigation (crates, licences, runtime). The first dock has the
  clock only. Power actions run /usr/bin/systemctl by absolute path;
  only power off and reboot ask for confirmation. The tray gets its own
  trust investigation.
- Recents (owner): recently launched apps only: app ids and timestamps,
  the last 20, in a file of mode 0600 under ~/.local/state/sash/; a
  clear action; never in the debug recorder.
- Contrast (owner):
  - Superseded (owner, M18b): the palette, the derived tokens and the
    35% level ("Theme, decorations and focus (M18b, owner)"); the
    thresholds stay.
  - Text at 35% alpha only for disabled items and decoration.
  - Non-text glyphs need 3:1 against their background.
  - The accent is never body text on dark backgrounds.
  - Text on a filled accent uses a darker derived accent token.
  - Light-mode secondary text: the smallest passing alpha is computed;
    a change of up to 5 points is approved.
  - A test fails if any token pair is under its threshold.
  - Derived tokens are reported with labelled hex values. Any other
    palette change goes back to the owner.
- Running states (owner): not running, running, running with focus;
  shown by shape, with accessible state names.
- Tests reaching sash-wm (owner, M17): sash-ui's test clients run in
  sash-wm's test harness (a dev-dependency) on in-process privileged
  connections. Enforced: `cargo tree -p sash-wm -e normal,build` holds no
  sash-ui and none of its client-only crates that sash-wm does not
  already use; no test-only code or strings in any release binary; the
  dev-dependency changes no feature of a shared crate in normal builds
  (cargo tree -e features compared before and after, reported).
  Because the in-process connection skips the real spawner, one
  real-process test is required when sash-shell exists (E6): sash-shell
  started through spawn_privileged gets the privileged globals, and an
  app it starts does not.
- M17 = E1 and E2, a report and a STOP after each; tags m17a and m17b
  after each step; standard checks (tools/check-all.sh, trixie, the VM
  scenario, a fresh clone, pinned similarity). E3 is not started.
  - E1: the sash-ui skeleton; a test-only privileged layer-surface panel
    drawing a rectangle and text (sash-text); shm buffers; damage-
    limited upload; idle 0 frames; ABGR8888 in sash-wm. Goldens; the
    upload cost measured at the panel size and at a full-screen size.
  - E2: layout, label, icon, button, the focus model, accessible names,
    contrast tests, keyboard navigation; the ~180 ms animation never
    delays logical state. The text field and the scrolling list wait
    for the launcher.
- After E1 (owner; E1 accepted, tag m17a):
  - The launcher (E7) is a partial-damage client: a full-screen
    5120x1440 upload (3.7 ms p50, 5.3 ms p95, measured in E1) is
    accepted once, when it opens, and never per frame. How
    click-outside-to-close works without a full-screen buffer is a
    proposal in docs/plan.md; the owner is asked before E7.
  - The terminal while the shell is dead (approved as proposed): a
    release keybind starts a terminal from a compiled-in list of
    absolute, root-owned paths, unprivileged, with the dock's clean
    environment, always available (not only while sash-shell is dead);
    a notice says that sash-shell is not running; every use is logged.
    The chord is proposed with E6: it clashes with nothing, is listed in
    a "recovery" table in docs/keybinds.md and has a test.
  - The restart backoff and cap for sash-shell come with E6.
- E2 rules (owner, after E1):
  - Widgets: layout, label, icon, button; the focus model, accessible
    names, keyboard navigation, contrast tests. No text field and no
    scrolling list yet.
  - A test fails if any interactive widget has no accessible name.
  - Focus rings are never colour-only.
  - Layout in logical pixels; goldens at scales 1, 1.5 and 2.
  - All text goes through sash-text. Strings from apps are the
    untrusted type (sash-text's client text) and never reach the
    recorder or logs.
  - The ~180 ms animation never delays logical state: fake-time tests,
    including an animation interrupted by a new change.
  - The report gives the derived contrast tokens with labelled hex
    values and their ratios.
  - Standard checks (tools/check-all.sh, trixie, the VM scenario, the
    fresh clone with the same runner output, pinned similarity); tag
    m17b after E2; STOP. E3 is not started.
- After E2 (owner; E2 accepted, tag m17b):
  - Interactive shapes get an outline or a state shape, never only a
    fill (the dark accent fill against the dark surfaces is only
    2.25-3.37:1). The derived accent fills #006CDA (dark) and #006ADE
    (light) are a floor: a test fails if they are made lighter.
    Superseded in part (owner, M18b): the derived fills and their floor
    test are removed; the outline-or-state-shape rule stays.
  - Tab order is the document order of the widget tree, not screen
    position.
- E3 rules (owner, after E2): icon lookup and SVG.
  - One first-party icon set for chrome, Lucide (ISC) or Tabler (MIT),
    chosen by comparing coverage of the glyphs needed (power, restart,
    suspend, search, folder, grid/apps, close, window states without
    minimise, settings, clock, network, volume, notification); a
    consistent stroke width and a 24 px grid. Never mix sets. A contact
    sheet of the chosen glyphs: an offscreen screenshot of the test
    panel. NOTICE carries the attribution, quoted from the upstream
    licence file.
  - SVG through resvg (licence, crate count, MSRV checked). SVG from apps
    and themes is untrusted: an input size cap, nesting and element-count
    caps, no external references, no scripts, no fonts from outside, a
    time budget per icon. A failure gives a fallback icon, never a crash.
  - Theme lookup per the freedesktop Icon Theme Specification:
    index.theme parsing; directory types and sizes (Fixed, Scalable,
    Threshold); inheritance with a depth cap and loops refused; the
    hicolor fallback; size matching with the output scale. Icon names
    come from untrusted app data: a name is a name, never a path (no
    traversal); the spec's absolute-path case is checked separately.
  - The system's Adwaita is loaded at runtime from /usr/share/icons
    only; docs/plan.md records its Debian package and licence for the
    .deb's Depends.
  - Symbolic icons are masks tinted with the theme text colour; the tint
    passes the 3:1 non-text rule on every surface (a test proves it).
  - A cache with a byte cap and LRU eviction (constants).
  - Tests: parsing (valid, missing, truncated, huge, binary garbage);
    loops and deep inheritance; traversal attempts; hostile SVG files
    (billion-laughs style, a huge canvas, external references,
    scripts); cache eviction never frees an icon in use; goldens of the
    contact sheet at scales 1, 1.5 and 2; a property test of size
    matching; a long fuzz-style proptest on stable. Measured: load and
    rasterisation time per icon at 24 and 48 px, cache memory, binary
    size added.
  - The icon widget loads names. App strings stay untrusted and never
    reach the recorder or logs.
  - Standard checks (tools/check-all.sh, trixie built with -p sash-wm
    only, the VM scenario, the fresh clone, pinned similarity); tag
    m17c after E3; STOP. E4 is not started.
  - Owner answers (E3): resvg 0.49.0 (default features off) and its
    crates are approved, and sash-ui moves to tiny-skia 0.12.0. Icons
    (hicolor, Adwaita, any theme) are looked up in /usr/share/icons and
    /usr/share/pixmaps only (root-owned; per-user and Flatpak icons show
    the fallback: known limit; superseded, owner 2026-12-14 and 2026-12-20:
    Flatpak's exports, the user's own icon folders and checked absolute paths,
    see "Icons everywhere"). png 0.18 becomes a normal dependency of
    sash-ui for PNG icons (no new crate); XPM is not supported. The time
    budget: caps on input size, element count, nesting and canvas size
    bound the work; parsing and drawing are each timed, and an icon over
    its budget becomes the fallback and is not tried again in the
    session.

## Text stack (owner, after M12; built in M14)

- cosmic-text and its crates are approved for a measurement only (binary
  size, frame time, cargo deny with the licence and crate list), done as
  M14's first step and reported before any use.
- The crate sash-text holds shaping, the glyph cache and CPU
  rasterisation, with no Wayland or UI code; sash-ui depends on it.
- The interface typeface is DM Sans everywhere (owner, 2026-12-26, superseding
  Manrope), SIL OFL 1.1, bundled with its licence and listed in NOTICE; code,
  the Text Editor's text and the Terminal are JetBrains Mono. The optical size
  follows the text's size (9 to 40), one rule in sash-text. DejaVu and Noto are
  fallbacks only, looked for at Debian's paths, then Arch's; Greek, Cyrillic and
  Vietnamese come from Noto Sans (Debian: fonts-noto-core).
- Window titles are untrusted input: length and content limits, fuzz
  tests, never recorded by the debug recorder.
- M14 (owner, after M13b), two steps, a STOP after each; M15 is not
  started:
  - sash-text: shaping, glyph cache, CPU rasterisation; no Wayland, no
    UI, no dependency on sash-ui. sash-ui will depend on it later;
    sash-wm may depend on sash-text only (never on sash-ui; tests: see "Project").
  - Typeface: DM Sans bundled; its SIL OFL licence and the attribution
    duty are recorded, and the licence file is kept next to the font
    file. DejaVu and Noto only as system fallbacks read from
    /usr/share/fonts, never downloaded or bundled.
  - Text from clients (titles, app ids) is untrusted: UTF-8 validated,
    length-capped, truncated with an ellipsis, never panics, and never
    written to the debug recorder, screenshots or logs.
  - Step 1, measure and propose (then STOP and ask): cosmic-text (current
    version) and its crates (licences through cargo deny, the crate list
    and count, MSRV, what each does, which are avoidable by disabling
    features); measured in a throwaway crate outside the repository:
    release binary size added, load time of the typeface and the fallback set,
    shape and rasterise time of a 40-character title at 13 px at scale
    1, 1.5 and 2, glyph cache memory after 1000 distinct titles,
    first-use latency; Danish letters, accents, CJK and emoji fallback,
    colour emoji and what to do about it; known limits stated plainly
    (bidi, IME, vertical text, hinting on a 5120x1440 panel); brief
    alternatives (fontdue, ab_glyph, swash with own shaping); a proposed
    API and crate layout. No code in the repository.
  - Step 2 (after approval): build sash-text: font loading, shaping,
    single-line layout with ellipsis, a glyph cache with a size cap and
    eviction, CPU rasterisation to ARGB8888 at a given scale, text
    measurement; constants for the cache size, the maximum text length
    (bytes and glyphs) and the number of fallback fonts. Tests: golden
    images (Latin, Danish letters, accents, CJK, an emoji fallback) with
    stated tolerance rules; truncation at every position; zero-width and
    combining characters; right-to-left strings (documented as rendered
    but not reordered, if true); invalid UTF-8 and overlong strings
    never panic; a fuzz target for the public API, run for a stated
    time; property tests of measurement against drawn bounds;
    determinism between runs; timing and memory as in step 1; a test
    that nothing from titles reaches the recorder, screenshots or logs.
    Standard checks, trixie, fresh clone, similarity (pinned
    references); push main, tag m14 after step 2 only, STOP.
- Decisions after M14 step 1 (owner):
  1. Engine: swash alone, behind sash-text's own API. No cosmic-text, no
     deny.toml exceptions. docs/plan.md records the MSRV and maintenance
     state of swash and its crates and the exact new crates in Cargo.lock.
  2. Colour emoji stay in colour. The fallback order is a constant, with
     Noto Color Emoji before DejaVu Sans; a test proves the two emoji that
     came out monochrome in the measurement (😀, ❤) come out coloured.
  3. DM Sans is embedded (include_bytes) with OFL.txt beside it in
     sash-text/fonts/; NOTICE lists it; the .deb (when packaging exists)
     installs the licence. Weights 400 and 500: confirmed as instances of
     the variable font (wght axis) or static files, and shown to render.
  4. Tests: a long-running proptest on stable (duration and case count
     stated). cargo-fuzz is a later task (docs/plan.md): a separate fuzz/
     directory outside the workspace, nightly only, never in a normal or
     release build, done before the v1 gates.
  5. Constants: glyph cache 4 MiB in total across all scale factors, LRU
     eviction; client text 1024 bytes and 256 glyphs; at most 8 fallback
     fonts. Right-to-left text is drawn but not reordered in M14 (known
     limit); bidi is on the roadmap before the first apps that show user
     content (Text Editor, Files).
  6. The font size is a constant, compared by eye on hardware at 13, 14
     and 15 px at scale 1; no setting.
  7. Goldens needing the Noto fallback fonts (CJK, emoji, and the Arabic
     and Devanagari report) run in the debian:trixie container with the
     trixie font packages (tools/text-goldens.sh); where the fonts are
     missing those tests say "skipped: font not installed" visibly, never
     a silent pass. DM Sans-only goldens run everywhere.
  Step 2 also: goldens for Latin, Danish, accents, CJK and emoji fallback,
  plus a report (not pass or fail) for Arabic and Devanagari; the client
  text type has no Debug or Display output; truncation at every byte
  position; zero-width and combining characters; invalid and overlong
  input never panics; determinism; measurement against drawn bounds;
  cache eviction never frees a glyph in use; timing and memory as in
  step 1 on the real crate; a test that nothing from titles reaches the
  recorder, screenshots or logs.
- After M14 (owner):
  1. Superseded (owner, 2026-12-20): fallback fonts that are root's own files no one
     else may write are memory-mapped read-only, so every process shares one copy
     (Noto Sans CJK ~20 MB, Noto Color Emoji ~10 MB); other files are read into
     memory as before. The bundled fonts stay embedded.
  2. The release profile's panic strategy is unwind (Cargo's default; no
     profile sets it). It is not changed without asking. A release-build
     test proves a panic inside the swash call is caught and the line
     becomes an ellipsis.
  3. The golden test runner prints the skipped goldens with their reason
     and never counts them as passed.
  4. Right-to-left: each run is reordered by swash; the full bidi
     algorithm (paragraph direction, bracket mirroring) is missing; the
     Arabic result is unverified by a reader.
  5. Recorder bundles that predate the app-id fix are removed from the
     test fixtures; the fixture check covers every fixture.

## Window titles (M15, owner)

- sash-wm depends on sash-text only, never on sash-ui (a test-only dev-dependency is allowed, see "Project").
- Titles come from xdg_toplevel.set_title and are untrusted: held as
  sash-text's client text (1024 bytes, 256 glyphs, ellipsis). Never
  logged or recorded, never in outline screenshots, bundles or replay
  fixtures; the leak test covers the bars. app_id is never a fallback:
  a window with no title shows an empty bar.
- Bars exist only on floating windows (also snapped and maximized,
  M11b): tiled windows show no title (known limit; the dock and the
  Activity Manager will show titles).
- Bar layout: the buttons on the left as built; the title follows them,
  left-aligned, with 12 px padding, cut with an ellipsis at the right
  padding. No tooltips, no double-click action. Superseded (owner, M18b):
  centred after reserving 3 x 34 + 8 px on both sides; colours and
  weights as in "Theme, decorations and focus (M18b, owner)".
- Typeface DM Sans at 13 px (a constant). Focused: weight 500, #FFFFFF at
  92% alpha; unfocused: weight 400, #FFFFFF at 55% alpha. Focus shows by
  weight and brightness as well as the border, not by colour alone. The
  contrast of the unfocused title on the bar fill #2C2C2E is reported.
- Debug builds only: SASH_DEBUG_FONT_PX sets the title size, to compare
  13, 14 and 15 px by eye on hardware; tools/check-release.sh proves it
  is absent from release builds. No setting.
- Scale: the drawing takes the output scale; only 1 is used until
  fractional scale exists; goldens test 1.5 and 2 through the API.
- Redraw: a title change redraws only that window's bar, at most once
  per frame and at most 20 shapings per second per window (the rest
  coalesced, the last title wins). A client changing its title 10 000
  times a second must not raise CPU use visibly (tested). Glyphs come
  from sash-text's cache.
- The window list sends the shell at most 20 title or app id updates a second per
  window; the last always arrives (owner, 2026-12-20).
- Hit-testing: the title area is part of the bar and is the drag
  handle; nothing else changes.
- Tests: bars with Latin, Danish, accents, CJK, emoji and an empty
  title; very long, invalid and zero-width titles; truncation at the
  button and padding edges at several widths; a title change while
  dragging, snapped, maximized and fullscreen (no bar); focus changes
  weight and brightness; goldens at scale 1, 1.5 and 2 (trixie); the
  leak test over bars; replay fixtures still match; property tests keep
  every layout invariant; the VM scenario (foot sets a title, the bar
  shows it, the outline screenshot shows no text).
- Measure: bar redraw time, the title spam test, binary size added, idle
  CPU and RAM with 10 windows with bars. Standard checks, similarity
  (pinned), push main, tag m15, STOP. M16 is not started.

## Protocol support and known limits

- xdg popups are supported from M7 (see "Popups (M7)").
- zwp_linux_dmabuf_v1 (version 5) and wp_cursor_shape_manager_v1 from M8.
  Smithay 0.7 renumbers dmabuf planes and checks neither a format's plane
  count nor the modifier, so sash-wm pre-checks zwp_linux_buffer_params_v1
  creates (incomplete, invalid_format) before Smithay sees them. Explicit sync
  (wp_linux_drm_syncobj_v1) from 2026-12-17 (see "Explicit sync").
- `wl_data_device_manager` (version 3) from M10: clipboard and drag and
  drop (see "Clipboard and drag and drop (M10)"). No primary selection,
  no data-control.
- `zxdg_decoration_manager_v1` (version 1) from M11b: every negotiating
  client is answered server_side (see "Decorations (M11b, owner)").
- `zwlr_layer_shell_v1` (version 4, what Smithay 0.7 offers) from M13b:
  privileged, visible only to clients started by sash-wm (see
  "Layer-shell (owner, after M12; built in M13b)").
- xdg-shell protocol errors are limited by Smithay 0.7, which does not
  expose a toplevel's `xdg_surface`:
  - a buffer before the first `ack_configure` gets
    `xdg_surface.not_constructed`, not `unconfigured_buffer`;
  - an invalid window geometry (width or height <= 0) is ignored and
    logged, not answered with `xdg_surface.invalid_size`.
  Do not claim full xdg-shell spec conformance.
- Negative `xdg_toplevel` min/max sizes are rejected by sash-wm before
  Smithay sees them (Smithay 0.7 panics on them in debug builds).
- From 2026-12-16, unprivileged, version 1 each:
  - `zwp_pointer_constraints_v1` and `zwp_relative_pointer_manager_v1`: a lock or
    confinement holds only while its surface has the pointer and its window the keyboard,
    and no grab, drag, grabbed popup, switcher, exclusive layer surface or session lock is
    up; a locked pointer sends only relative motion (no motion, frame or focus change); the
    cursor hint is honoured on unlock when it lies on the surface. Nested: relative motion
    comes from absolute positions (known limit).
  - `xdg_wm_dialog_v1`: focus moving to the parent of a shown modal dialog goes to the
    dialog and raises it; the typing guard still wins.
  - `zxdg_exporter_v2` / `zxdg_importer_v2`: an imported parent makes a window its dialog
    under the forced-floating rules; a parent change (also set_parent) applies at once.
  - `wp_single_pixel_buffer_manager_v1`, `wp_content_type_v1` (kept, unused) and
    `wp_fractional_scale_manager_v1`.
- From 2026-12-17, open to every client: `wp_viewporter` (version 1);
  `wp_fractional_scale_manager_v1` sends the output's scale (1, 1.25, 1.5, 1.75 or 2)
  and resends it on a change; wl_output.scale and wl_surface.preferred_buffer_scale carry
  its ceiling. `org_kde_kwin_server_decoration_manager` (version 1): Server mode gets
  Sash's bar, Client mode is honoured (GTK asks Client for header-bar windows).
- The session's display (owner, 2026-12-17): the shell, when sash-wm runs the session,
  sends WAYLAND_DISPLAY, DISPLAY, XDG_CURRENT_DESKTOP and XDG_SESSION_TYPE to the
  bus's activation environment and systemd's user manager, so services started on
  demand (the GTK file chooser behind "Save as") find the display.
- From 2026-12-17, the shell only: `ext_image_copy_capture_manager_v1` with the output
  and toplevel capture sources (version 1; see "Screen sharing").

## Scale S1 (owner, 2026-12-17)

- docs/display-workspaces-investigation.md, section 2, step S1, built in sash-wm only:
  S2 (fractional scale and viewporter in sash-ui and the apps) and S3 (the Settings
  row, a `monitor.scale` key and the confirm-or-revert trial) are not started.
- The output's logical size is round(physical / scale); its outer edges are pinned to
  0 and the physical size and every other edge is placed from the nearer output edge,
  so coverage is exact at every scale.
- The outline is one physical pixel at every scale; where the 1 logical px border band
  is wider, the rest is the bar's tone. A client buffer up to 2 px off its frame is
  drawn stretched into the frame (no seam). The cursor loads the next larger theme size
  and scales it down.
- Debug builds only: SASH_DEBUG_SCALE (1, 1.25, 1.5, 1.75, 2) chooses the scale until
  the setting exists; tools/check-release.sh proves it absent from release builds.

## Scale S2 and S3 (owner, 2026-12-19)

- sash-ui uses wp_fractional_scale_v1 and wp_viewporter on every surface (windows,
  popups, layer, lock, drag pictures): buffers round(logical x scale) per edge, halves
  up; the viewport destination is logical; the integer buffer scale only when either
  protocol is missing. Apps see logical pixels everywhere (Configured, damage, input,
  blur); only the draw canvas is in buffer pixels; `Ctl::scale` gives the scale.
- `monitor.scale` (1, 1.25, 1.5, 1.75, 2; default 1), under "monitors" on the closed list:
  Settings > Displays has a Scale dropdown (100% to 200%); sash-wm applies it at once on
  the mode trial (15 s, Keep or Go back; mode and scale share one trial) and saves it
  only when kept. Debug builds: SASH_DEBUG_SCALE overrides at startup only. The login
  screen stays at 1 (it reads no settings); X11 apps stay soft above 1 (known limits).
  Details: docs/plan.md ("Scale S2", "Scale S3").

## Orientation (owner, 2026-12-19)

- `monitor.transform` (normal, 90, 180, 270; default normal), under "monitors" on the
  closed list; only Settings sets it. Settings > Displays has an Orientation dropdown
  (Landscape, Portrait, Landscape flipped, Portrait flipped). A new transform applies at
  once and joins the mode and scale trial (15 s, Keep or Go back; tried together, kept
  or reverted together); saved only when kept, applied at startup. The login screen
  stays upright.
- Everything sash-wm lays out and draws is upright (the mode's size swapped for 90 and
  270): the layout, gaps, layer-shell, every render element, the blur and every
  offscreen picture (screenshots and screen capture come out upright); only the frame
  is turned, by Smithay with the inverse of the output's transform (the nested window
  composes it with its flip). Absolute pointer positions are turned back; relative
  motion is unchanged. The DRM cursor stays on its plane (Smithay draws it turned).
  An output size change (mode, scale, transform) re-configures layer surfaces at once.
- Clients are told through wl_output.transform only (preferred buffer transform stays
  normal). Details: docs/plan.md ("Orientation (owner, 2026-12-19), as built").
- Multi-monitor is next: docs/multi-monitor-plan.md, the owner's answers all as
  recommended (2026-12-19); M1 is built headless (no second monitor on the owner's desk).

## Multi-monitor M1 (owner, 2026-12-19), as built

- docs/multi-monitor-plan.md M1, the 14 answers as recommended. Layouts in each monitor's own
  coordinates; outputs left to right, tops aligned, the first the primary. The focus monitor
  holds the keyboard's window; the active monitor had the last real input (placement, layer
  surfaces with no output, workspace keys, the switchers).
- The pointer crosses shared edges, clamped to the union; snap triggers on outer edges only.
  New windows on the active monitor, dialogs on their parent's; a token's window moves to the
  token's monitor. mod+arrows cross and wrap; mod+Shift+arrows move a tile across a shared edge
  or a floating window to the monitor that way; mod+Ctrl+arrows focus the monitor that way
  (wrapping, M1.8b). Fullscreen per monitor. Drags cross monitors; a dragged tile tiles where dropped.
- Lock: one lock surface per output; with several monitors `locked` only after every lit
  output presented its own lock surface.
- sash_shell_v1 version 22: get_output and sash_shell_output_v1; the old events and requests
  mean the primary. Alt+Tab lists every monitor's shown workspace. A wallpaper on every
  output; banners and the screenshot tool on the primary.
- Debug builds only: SASH_DEBUG_OUTPUTS (2, 3) splits the nested window; proven absent from
  release builds by tools/check-release.sh.
- The shell on every monitor (M1.8b): a dock on every monitor (the same pins, size and side;
  the tray only on the primary's; each dock's workspace chips are its monitor's; every dock
  lists every monitor's windows, the dot when shown on their own monitor; menus, popovers
  (the Layout switch included) and the launcher from a tile act on that dock's monitor; a
  window's minimize target is its own monitor's dock). The lock screen's field follows the
  active monitor (the others show the lock screen's clock only: its picture, the date as
  the preset says and the time, no field, notifications, widgets or controls, no input;
  owner, 2026-12-20). Print freezes every monitor: the tool on
  the pointer's monitor is in use (bar, keys), Screen takes the monitor under the pointer; an
  area stays within one monitor. Identify shows each monitor's own number. mod+Ctrl+arrows
  wrap across the arrangement (owner, 2026-12-19).
- Details: docs/plan.md ("Multi-monitor M1 (headless), as built", "The shell on every
  monitor (M1.8b), as built").

## Several displays, M2 and M3 (owner, 2026-12-20)

- The DRM backend drives every connected connector of the one GPU as a head (its own
  CRTC, mode by the M9 rule, compositor, output, pacing, cursor plane, flip watchdog,
  night light ramp), in connector-id order; the first is the primary. Each mode passes
  its own TEST_ONLY commit and, with several heads, one combined TEST_ONLY commit of all
  of them (a driver refusing combined tests falls back to one head at a time, logged); a
  head with no mode left beside the others stays dark; no head at all leaves the display
  untouched and exits. The cursor is drawn only on the head under the pointer.
- Hotplug: on the merged re-check, a new display gets a head and an output (inserted by
  connector order); a display gone while another is lit is removed (its workspaces move
  whole to the primary, floating windows clamped to fit, and come back with the same
  connector in the session); the last lit display keeps the old rule (dark, windows stay).
  A display whose mode list changes only updates Settings.
- Settings keys: `monitors` and `monitor.<connector>.*` (try, scale, transform settable);
  one trial covers every display changed; kept per connector in the state file for real
  displays only; the plain monitor.* keys stay the primary's alias until M4; the plain
  values move to the primary's connector at the first start.
- The login screen is on the primary; other outputs show its wallpaper.
- The GPU (owner, 2026-12-22): udev's primary GPU (the one the firmware booted on) only
  when a display is connected to it; else the first GPU with a connected display (sysfs
  connector status); else the primary as before. An iGPU with nothing plugged in no
  longer stops Sash with "no connected display" when the kernel numbers the cards the
  other way round.
- SASH_DEBUG_REJECT_MODES takes CONNECTOR:WxH@R (debug builds only).
- Not built: the Displays arrangement editor (M4, design values first), screen capture of
  non-primary outputs, a second GPU. Not verified on hardware until
  docs/multi-monitor-hardware.md is run by the owner.

## Multi-monitor M4 (owner, 2026-12-20), as built

- Keys under "monitors": `monitor.<connector>.position` ("x,y"; sash-wm normalises:
  touching, no overlap, top left 0,0), `.logical` (sent), `.default_mode`, `.dock_position`
  (a side another display touches is refused; if a later move shares it, the dock shows on a
  free side and the choice is kept), `monitors.primary`; saved per connector for real
  displays only. The plain `monitor.*` protocol keys are removed (state-file plain lines stay
  for the primary).
- An arrangement or main-display change applies at once, not on the trial. Numbers stay by
  connector order. The global default layout and dock position (Desktop and dock) set every
  display and clear per-display choices. The main display gets banners, the tray, the main
  wallpaper and desktop items.
- Settings > Displays: one display looks as before; with several, the arrangement drawn to
  scale (click, drag with snapping, arrow keys), Main display, Dock position (free sides
  only), Default layout, per display Resolution, Refresh rate, Scale, Orientation. Values:
  docs/design.md "Displays, several" (PROPOSAL). Unselected displays in the arrangement are
  the page surface inside a 1 px tertiary ring (at least 3:1 against the card in both
  appearances; owner, 2026-12-20).
- The dock menu has "Move to display N" for a single window with several monitors (every
  display but its own, by number), sent as sash_shell_output_v1.move_to_workspace with that
  display's shown workspace; a floating window keeps its place in the usable area, a tile
  goes in by the insertion rule; minimized, fullscreen and dialog windows move as with
  "Move to workspace" (owner, 2026-12-20).
- A press on the dock while the launcher is open closes the launcher and does what it does
  on the dock (the launcher's own tile only closes it); sash-wm's dismiss grab lets presses
  on the shell's dock through. A press elsewhere still only closes the launcher (owner,
  2026-12-20).
- Clipboard keeping: built (see "Clipboard keeping").
- A dock's "Move to workspace N" lists its own monitor's workspaces and leaves out only the
  window's current one, and only when the window is on that monitor (owner, 2026-12-20).

## Icons everywhere (owner, 2026-12-20)

- One app and icon resolver in sash-ui (`icon::resolve`, `Apps::for_app_id`,
  `Apps::for_program`, `Apps::for_stream`) for every place that shows an app: the dock,
  the switchers, the launcher, desktop shortcuts, quick settings and Settings > Sound,
  Settings' Apps, defaults, Notifications and Updates, the lock screen's media card and
  notification cards, notification banners (through the desktop-entry hint), the dock
  menu's actions and System monitor.
- A window's app, ignoring case, by the first rule that finds one: the desktop file id,
  StartupWMClass, the id's last dotted part, the app id's last dotted part as the id,
  Exec's or TryExec's program (never a launcher such as env or flatpak); within a rule a
  shown entry before a NoDisplay one, then one with an Icon=, then scan order.
- An app playing sound: its stream's `pipewire.access.portal.app_id`, `application.id`,
  `application.process.binary`, then its shown name; read by `wpctl inspect` on the node
  and its client once per stream, on the shell's system thread, keeping only those keys
  and `application.icon-name`/`icon_name` (never media.name). Client text, never logged.
- Icon folders: `~/.icons` and `$XDG_DATA_HOME/icons` first (the user's own files),
  /usr/share/icons, the other `$XDG_DATA_DIRS/*/icons` only when both are root's, then
  Flatpak's exports, then /usr/share/pixmaps. Same caps and budgets.
- The fallback chain before the generic glyph: the Icon= name, `<name>-symbolic`
  (tinted), the name less its last `-part` again and again, the main category's generic
  icon (Categories=), the theme's `application-x-executable`, then Sash's own glyph. A
  window of no installed app first tries its app id (as given, then lowercase) as names.
  Looks: an app whose icon is missing now shows Adwaita's coloured program icon instead
  of Sash's glyph.
- Absolute Icon= paths: .png or .svg only (never .xpm), no "..", links resolved, a
  regular file, inside a root-owned icon root or system data directory, or inside the
  user's data home and owned by the user, on the same filesystem as that folder; then
  its file name is tried as a name.
- The icon folders' listings, index files and misses are read again whenever the app
  list is (an app installed while the shell runs gets its icon) and on a theme change.
- Later, not built: icons a window sends (xdg-toplevel-icon, X11 _NET_WM_ICON) and
  matching a window by its launch token.

## Monitor brightness (owner, 2026-12-20)

- docs/brightness-investigation.md, the owner's answers as recommended. External monitors
  over DDC/CI from sash-shell (i2c-dev through nix's ioctl macros, no new crate; on the
  "sash-ddc" threads), a laptop's panel through logind as before, and every other display
  with a colour ramp dimmed by sash-wm in software.
- Permission (option c): data/udev/60-sash-ddc.rules gives the user at the seat (uaccess)
  the I2C buses of display controllers only (`ATTRS{class}=="0x03*"`), with
  data/modules-load/sash-i2c-dev.conf loading i2c-dev; tools/install-sash.sh installs both
  under /usr/lib and applies them when new or changed. Never the SMBus. Claude never runs
  sudo for it.
- A display's bus: its `ddc` link, then its DP AUX adapters; on NVIDIA (no links) the
  card's adapters are read for their EDID, which must equal the connector's. Two connected
  displays with the same EDID are never guessed (software dimming). Nothing about buses is
  stored. The EDID and anything a monitor says are client text: never logged or recorded;
  logs name only the connector and the bus number.
- Keys under "monitors": `monitor.<connector>.brightness` (5 to 100 in steps of 5) and
  `.brightness_via` (ddc, backlight, software, none). Only the shell sets `brightness_via`
  (a claim; "software" hands it back); sash-wm sends the claim, else software where a ramp
  exists, else none, and drops the shell's claims when its connection closes. DDC and
  backlight values are relayed, kept in memory only; the software value is saved per
  connector across logins (100 is not stored). `monitor.brightness_read` (Settings only,
  relayed, never stored) asks the shell to read the monitors again (the Displays page
  opening); quick settings opening does the same. Never polled.
- Software dimming: the ramp's factor k = (p/100)^(1/2.2), multiplied into the night light
  ramp; used only where neither DDC/CI nor a backlight drives the display.
- The shell writes a monitor at most once every 250 ms, the newest value wins and the last
  one is always written; three failed transactions in a row hand it back to software
  dimming until it is plugged in again.
- The brightness keys move every display by 5%, each kept within 5 to 100; the indicator
  shows the display with the last input. Quick settings' bar is the dock's display; an
  arrow lists the others (docs/design.md PROPOSAL). Settings > Displays has a Brightness
  row per display with a line saying how it works.
- Only the owner's hardware run verifies the real buses (which NVIDIA bus answers, whether
  the monitor answers VCP 0x10).

## Drives everywhere (owner, 2026-12-19)

- Files' Devices shows every block with a filesystem, internal partitions too, except system
  plumbing: HintIgnore, loop devices, swap, EFI system, BIOS boot, Microsoft reserved,
  Windows and OEM recovery and Linux boot partitions (GPT type GUIDs, MBR types, the GPT
  "required" attribute, a small EFI-like FAT partition on an internal disk), and anything
  mounted at a system place. Locked LUKS containers stay hidden (unlocking is not built);
  their unlocked block shows.
- Mounting happens only on a press, with interactive authorization allowed: Sash's polkit
  agent asks for the password where the system wants one; a dismissed prompt or a refusal
  is said calmly. Never auto-mount.
- No polling: the list follows UDisks2's signals (ObjectManager, PropertiesChanged, the
  name's owner); a 2 s re-read only while they cannot be heard or a read failed.
- sash-shell watches UDisks2 on the system bus with sash-files' drives code (no new crate):
  a removable or USB drive that appears after the shell started gets one notification per
  disk (the shell's own note: its name, Open and Eject; Do not disturb applies); none for
  drives present at start, internal drives, or while locked. Open mounts if needed and shows
  the folder through the folder's default app (Files through sash_files_v1); Eject unmounts
  every filesystem and powers the drive off, then says it can be removed. A notice whose drive
  goes away is closed.
- Labels, names and mount paths are client text, never logged or recorded; zbus errors are
  never formatted (only the error name is compared). Tests use a stand-in UDisks2, never the
  owner's buses.

## GTK theme (owner, 2026-12-17)

- docs/gtk-theme-investigation.md, the owner's answers all as recommended. sash-theme
  generates Sash, Sash-dark and Sash-<accent>[-dark] for GTK 3 and 4 from its tokens
  (data/gtk/themes; a test fails if a committed file is out of date or a template holds
  a colour literal): the window chrome (header bars, their buttons, the title) and the
  accent only. tools/install-sash.sh installs them in /usr/share/themes and DM
  Sans with its licence in /usr/share/fonts/sash; a Manrope file an earlier install put there
  is removed only when its checksum is ours and the installed shell no longer uses it.
- sash-shell's portal Settings backend also answers the GNOME keys gtk-theme, font-name
  and button-layout (`close,maximize,minimize:`), following appearance and accent live. Apps Sash
  starts get GTK_USE_PORTAL=1 and GDK_DEBUG=portals; GTK_THEME is never set. Nothing is
  written to the user's gtk.css, settings.ini or dconf.
- Known limits: libadwaita apps take only the button layout; Flatpak apps do not see
  the theme; apps not started by Sash read GSettings; GTK 3 header bars are 36 px; the
  dim covers a self-decorated window's header bar too.

## Window button icons for other apps (owner, 2026-12-25)

- `data/icons/Sash` (installed as /usr/share/icons/Sash): only the four window button shapes,
  generated from sash-wm's glyphs, over Adwaita; for libadwaita and Firefox. Not a choice in
  Settings; Sash's own lookup never uses it.
- The portal answers `icon-theme` live: the theme chosen in Settings; with none chosen,
  `Sash`, but only where GNOME's own setting is Adwaita; else the user's own setting stands.
  Only installed themes are named. Nothing is written to the user's folders or dconf.
  Details: docs/plan.md ("The window buttons' icon theme").

## Screen sharing (owner, 2026-12-17)

- As built: ext-image-copy-capture-v1 with the output and toplevel sources, version 1,
  for the shell only (shm, ARGB8888 and XRGB8888; no cursor; no frame while locked; at
  most 8 sessions); sash_shell_v1 version 18 (`capture_sessions`) drives the dock's
  indicator with Stop, and the dock stays shown while anything is shared (not over
  fullscreen).
- The shell serves ScreenCast version 5 (monitor and window, cursor hidden, no restore
  tokens: a picker every time, starting on Cancel, shown windows only) and streams
  through PipeWire (the pipewire crate in sash-shell only; sash-wm never connects;
  tools/check-deps.sh proves it). With no PipeWire when the shell starts, a Start fails
  with no picker. "Apache-2.0 WITH LLVM-exception" is allowed in deny.toml for
  target-lexicon, a build-time dependency of pipewire (owner).

## Build hygiene (owner, 2026-12-17)

- One cargo build, test run or check-all at a time on the owner's machine: parallel
  builds in helper worktrees stalled the owner's SSD (XFS blocked over 2 min). A
  stopped background task's child processes are killed by PID. Build caches are not
  deleted to free space without asking (rebuilds take hours).
- Debug builds keep line tables only (`[profile.dev] debug = "line-tables-only"`).
- Test servers take their own socket names (`sash-test-<pid>-<n>`, never `wayland-N`) and
  remove their sockets at the end (owner, 2026-12-20: parallel runs exhausted the 32
  `wayland-N` names and left stale sockets).
- Synced state-file writes never run on a main loop (owner, 2026-12-19: a synced write of
  the desktop's positions held the shell 3.5 s while the disk was busy): sash-wm's
  settings file goes through its settings-writer thread (the newest text wins, what waits
  is written at exit); the shell's recents, pins and desktop positions through its
  state-writer thread. A state file read again while the shell runs takes the text still
  waiting for that thread first (`Saver::waiting`; 2026-12-23).

## Apps fit any window size (owner, 2026-12-19)

- What does not fit is cut, never squashed or drawn over other content. Pages, sidebars
  and side panes are sash-ui scroll containers (`Node::scrolls`): the wheel, Page Up and
  Page Down, and keyboard focus scrolls into view. A side pane hides (its button
  disabled) when the main area would go under 233. No sideways scrolling (known limit):
  below an app's minimum width the page is cut at the right.
- Every app has small-size goldens and a check that the layout has no issues and every
  control can be tabbed to and is fully shown. Details: docs/plan.md ("Apps that fit any
  window size").
- Collapsible sidebars (owner, 2026-12-19): every app with a sidebar has a toggle (34 x 34,
  the sidebar glyph, "Show sidebar" / "Hide sidebar", pressed while shown) and Ctrl+B.
  Under a page of its minimum beside it (377; Settings 472) the sidebar collapses by
  itself and docks again when the window grows, unless hidden by hand (Files remembers
  that in its state file, the rest per window for the session). In a narrow window the
  toggle shows it over the page on the popover surface, closed by a choice, Escape or a
  press beside it. Minimum sizes: Settings 480 x 300, Software 425 x 300, Files
  506 x 340, file dialog 548 x 340, Gallery 440 x 300, System monitor 564 x 300, Text
  Editor 420 x 300, Calculator 300 x 300, Calendar 420 x 300. Details: docs/plan.md ("Collapsible sidebars").
  Changed (owner, 2026-12-25): the toggle is in the window's bar (28 x 28); Files' is a menu
  button under 720 wide; Settings' minimum is 480 x 334 with its bar.

## Explicit sync (owner, 2026-12-17)

- Electron apps flickered on the owner's NVIDIA card (driver 620) and not on
  Hyprland: sash-wm sampled GPU buffers before they were drawn. sash-wm offers
  `wp_linux_drm_syncobj_manager_v1` (version 1, open to every client, Smithay's
  `drm_syncobj`) on the DRM backend when the device can wait on syncobj points
  (`supports_syncobj_eventfd`); nested and in tests it is not offered.
- A commit bringing a new dmabuf waits (a transaction blocker, syncobj.rs) for its
  acquire point, else for the dmabuf's implicit fence. Release points are signalled
  by Smithay when the buffer is no longer used.
- At most 16 commits per surface wait for their buffer; the commit beyond it is never
  applied and the client is disconnected (wl_display.error.no_memory), as for too many
  binds (owner, 2026-12-20).

## Backends and frame pacing

- Nested (winit) backend only: the EGL swap interval is set to 0 and
  frames are paced by the host's frame callbacks via winit. Smithay
  leaves it at 1, which blocks every swap for about one frame.
- The DRM backend paces by vblank / page flip, not by swap interval.

## Settings and configuration

- The compositor owns all settings.
- No Lua, no scripting, no plugins, no user config file.
- Clients (Settings app, shell, CLI) talk to the compositor through a
  native Sash protocol.
- The settings list is closed. Do not add a setting without asking.
  The complete list:
  - appearance (dark / light / auto)
  - accent
  - transparency (default 60)
  - effect toggles
  - per-monitor default mode
  - snap zones
  - wallpaper
  - keybinds
  - monitors
  - dock position (bottom, left, right; per monitor; owner, after the
    design phase)
  - focus follows cursor (default on; owner, after the design phase)
  - effect toggles include animations (default on; owner, 2026-12-10)
  - effect toggles include the glass effect; blur strength, icon theme
    and interface font (DM Sans; the setting chooses only its size) (owner, 2026-12-12,
    "Panels from the mockups")
  - Software's online information, `software.online` (ratings, reviews and
    screenshots; default on; owner, 2026-12-14)
  - automatic app updates, `software.auto_update` (on, off; default off; set by Settings
    and Software; owner, 2026-12-23)
  - the lock screen presets, `lock.preset` and `lock.preset.1` to `lock.preset.8`
    (owner, 2026-12-15)
  - the Calculator's online currency rates, `calculator.online` (default on; owner,
    2026-12-15)
  - desktop items, `desktop.icons` (default on; owner, 2026-12-15)
  - media covers from the internet, `media.online` (default on; owner, 2026-12-16)
  - power, `power.screen_off`, `power.lock` (never, 1, 2, 5, 10, 15, 30 min;
    default 5; owner, 2026-12-16) and `power.sleep`
  - the dock (owner, 2026-12-16): `dock.icon_size` (34, 44, 55, 72, 89; default 55),
    named Extra small, Small, Medium, Large and Extra large in Settings (owner, 2026-12-22),
    `dock.autohide` (default off), `dock.tray` (default on), `dock.workspaces` (default on;
    owner, 2026-12-23); the launcher key,
    `launcher.key` (super_space, super, alt_f1; default super_space)
  - privacy (owner, 2026-12-16): `privacy.location`, `privacy.camera`,
    `privacy.microphone` (on, off; default on: off turns that portal off for every app
    through the shell's Lockdown backend) and `privacy.recent_files` (default on: off
    hides Recent in the launcher and Files and clears the list once, with Undo)
  - display scale, `monitor.scale` (1, 1.25, 1.5, 1.75, 2; default 1; owner, 2026-12-19,
    "Scale S2 and S3")
  - orientation, `monitor.transform` (normal, 90, 180, 270; default normal; owner,
    2026-12-19, "Orientation")
  - brightness, under "monitors": `monitor.<connector>.brightness` (5 to 100, steps of 5;
    default 100; saved only for software dimming) and `monitor.<connector>.brightness_via`
    (ddc, backlight, software, none; set by the shell only) (owner, 2026-12-20, "Monitor
    brightness")
  - smooth scrolling, `pointer.smooth_scrolling` (on, off; default on; owner, 2026-12-26,
    "Smooth scrolling")
  - keep the desktop smooth, `session.keep_smooth` (on, off; default on; owner, 2026-12-23,
    "Keep the desktop smooth")
  - scroll speed, `pointer.scroll_speed` (50, 75, 100, 150, 200, 300 percent; default
    100; owner, 2026-12-19): sash-wm scales every client's scrolling (wheel and
    touchpad), Sash's apps, other apps and X11 apps alike; mod+scroll reads it unscaled. In
    Sash's apps a wheel notch is 55 px at 100% (PROPOSAL), and lists that move by rows move
    one row a notch, fractions kept (owner, 2026-12-23;
    not Files and its dialog: 55 px, 2026-12-26)
  - mouse acceleration, `pointer.acceleration` (on, off; default on; owner, 2026-12-22):
    off is libinput's flat profile, for mice only (a touchpad keeps its own curve)
  - the screen reader, `accessibility.screen_reader` (on, off; default off; owner,
    2026-12-20, "Accessibility")
  - notification sounds, `notifications.sounds` (on, off; default on; owner, 2026-12-20,
    "Notifications redesign")
  - per-app notification rules, `notifications.apps` (`id=panel|off`, comma-separated,
    ids ascending, at most 34 apps and 2048 bytes; the default, toasts, never stored;
    owner, 2026-12-16)
- Input (owner decision after M8, the "middle ground"): fixed defaults
  for now. The keyboard keymap honours XKB_DEFAULT_LAYOUT,
  XKB_DEFAULT_VARIANT, XKB_DEFAULT_OPTIONS and the other XKB_DEFAULT_*
  variables; nothing is read from system configuration. Key repeat
  600 ms / 25 Hz, libinput's default pointer speed, natural scrolling
  off, tap-to-click on. An "input" group (keyboard layout, key repeat
  delay and rate, pointer speed, natural scrolling, tap-to-click, cursor
  size: medium 24 (default), large 36, extra large 48) joins
  the closed settings list when the settings protocol is built; no
  input setting exists before then.

## Accessibility (owner, 2026-12-20)

- docs/accessibility-investigation.md, all nine answers as recommended. accesskit_unix
  (default features off, `async-io`, on the pinned zbus) and its 17 new crates are approved
  in sash-ui: every sash-ui app connects to the session bus for accessibility (sash-wm
  never does). One adapter per window and layer surface; idle until a screen reader turns
  `org.a11y.Status.IsEnabled` on.
- New setting `accessibility.screen_reader` (on, off; default off) and a Settings >
  Accessibility page; Super+Alt+S starts and stops the screen reader, also while locked.
- Keys for the screen reader (org.freedesktop.a11y.KeyboardMonitor) are served by sash-shell,
  mirrored to sash-wm over sash_shell_v1, and given only to the /usr/bin/orca sash-wm started
  (on the fixed list, unprivileged; checked by pidfd). No printable keys while locked or in a
  first-party password field. Order: VT switch, quit and recovery keys, then the screen
  reader's grabs, then Sash's keybinds, then the client. Never recorded.
- The lock screen is exposed as drawn (the password field a PasswordInput holding only the
  bullets; other monitors' lock clocks only the clock and date). Consent controls refuse
  AT-SPI actions (keyboard and pointer only). The greeter is not accessible until A5.
- Steps A1 (Settings and the launcher), A2 (the key path, starting Orca), A3 (the rest of the
  shell), A4 (text and the other apps), A5 (the greeter, investigated first); a report and a
  STOP after each. Tests use private buses only.
- A1 as built (2026-12-20): sash-ui has AccessKit, one adapter per window or layer surface an
  app exposes, only in processes whose main calls `sash_ui::a11y::enable()` (sash-settings and
  sash-shell for now); nothing is built or sent until a screen reader turns IsEnabled on; node
  ids stay stable across page rebuilds; screen-reader actions become keyboard input. Settings
  and the launcher (only while shown) are exposed. tools/check-deps.sh lists the accessibility
  crates as client-only. Details: docs/plan.md ("Accessibility A1, as built").
- A2 as built (2026-12-20): sash-wm starts /usr/bin/orca from the fixed list (unprivileged,
  clean environment; only when it runs the session, never in greeter mode or nested), stops it
  by its pidfd (SIGTERM, SIGKILL after 3 s), restarts it after 0.5/1/2/4 s, at most 5 starts in
  60 s; Super+Alt+S toggles the setting, and mod+Ctrl+S too (for nested runs), also while
  locked. The shell serves org.freedesktop.a11y.KeyboardMonitor only to the bus caller whose
  ProcessFD is the process sash-wm started (sash_shell_v1 version 23: the pidfd, the grab
  mirror, the keys; caps 16 modifiers, 256 keystrokes, 200 keys a second, 8 callers). Nothing
  that types reaches it while locked or while a first-party password field has the keyboard
  (sash_settings_v1 version 2 `set_secure_input`; sash-ui sends it for a focused masked field
  on an exposed surface, the polkit prompt while shown). Settings > Accessibility (eye glyph):
  the Screen reader switch, saying so when Orca is not installed. Known limits: Caps Lock as
  Orca's key still toggles; password fields not exposed to AT-SPI are not known to sash-wm.
  Details: docs/plan.md ("Accessibility A2, as built").
- docs/v1.md gate: "Orca reads and operates the shell, Settings and the lock screen by
  keyboard alone: every control has a role, a name and its state, focus is followed, Orca's
  own commands work, and the screen can be unlocked with it."

## Frame callbacks

- No frame callbacks to clients while the output is not presenting
  (for example a hidden nested window). Client requests are still served.

## UI

- First-party apps use sash-ui. Never GTK, never Qt.
- Shared parts (owner, 2026-12-26; the designs are in docs/components/):
  1. No colour, size or radius is written in an app. It comes from sash-theme or sash-ui.
  2. No app draws a control sash-ui has. If one is missing, it is added there first.
  3. Every part has all five states, dark and light, and works at 1, 1.5 and 2.
  4. Everything works with the keyboard and has a name for the screen reader.
  5. One accent button on screen. Danger only for what cannot be undone.
  6. A new part goes on these boards before it goes in the code.
  The boards decide how sash-ui's parts look; the board about a part wins over the general
  one, and where they are silent what is there stays. Answers and the nine steps:
  docs/components-investigation.md. One step at a time, a stop after each.
  Something the owner wants different gets a new board first, then the code (owner, 2026-12-27).
- Step 1 (built): sections, rows and radio buttons (docs/design.md, "ROWS AND SECTIONS"). No
  grey boxes; pages at most 620 wide (not the Disk Map or the lock screen's editor); a click
  anywhere on a row works its one clear control, never a slider, several choices or a red button.
- Step 2 (built): every button, switch, checkbox, radio button, segmented control, slider and
  level bar is sash-ui's; docs/design.md, "BUTTONS AND CHOICES", has the values and the few that
  keep their own look. Pointed at 5%, pressed 8%, nothing shrinks; disabled is an outline with
  secondary words; more than three choices is a dropdown. Movement is sash-ui's and follows
  effects.animations; a switch's knob slides from where it is drawn, also when its page is built
  again. What the boards do not show goes on a list for the owner, not into the code.
- `cargo run -p sash-ui --example components` shows the parts in every state (debug builds only,
  in no program); each new part is added to it.
- UX rules:
  - Enumerable values are pickers, never free text.
  - Every mouse action has a keybind.
  - No hidden controls.
  - Confirmations only for destructive actions.
  - Undo instead of dialogs.
- A picture with theme colours in it is made again in the same step as the theme change;
  `sash-shell/tests/live_look.rs` compares a live change with a fresh start (2026-12-28).
- A page built again between a press and its release keeps the click when the same control is
  still in the same place (sash-ui; 2026-12-26).
- DM Sans has no tabular figures: a value that changes by itself with something beside it
  uses `Node::steady` (the width of its text with every digit a 0; PROPOSAL).
- Design values (owner, after the design phase): docs/design.md is the
  frozen design spec. No colour, size, radius, gap, shadow or type value
  in code that is not in docs/design.md; ask before adding one.

## Working rules

- New area: investigate, report, then STOP and wait for approval.
- Confirm with the owner before moving to the next step or milestone.
- No features beyond what was asked.
- Report measurements and real test/command output, never "looks done".

## Process and privacy rules (owner, after M7)

- Never signal processes by name: no pkill, killall or pkill -f. Only
  kill PIDs you started, and record them when you start them.
- Run real clients (Firefox, pavucontrol, anything with personal data)
  only with a throwaway profile or a throwaway config directory. Look
  at every screenshot before keeping it; delete it at once if it shows
  personal content; never commit it.
- Do not run anything that needs a password, a login or the owner's
  network accounts.
- Clients that can reach the network or report crashes (owner, after
  M10; Firefox especially, any browser): started with
  MOZ_CRASHREPORTER_DISABLE=1, a throwaway profile, telemetry and
  updates off, and no network (a proxy to nowhere) unless a test needs
  it. Clients that can show device names or personal data (pavucontrol,
  file managers) get no content screenshots at all. Enforced in tools/:
  tools/measure/common.sh (`start_firefox`; `start_client` refuses
  browsers and marks no-capture clients, whose presence makes every
  capture a no-op) and tools/check-clients.sh (a static check of
  tools/).
- The scratchpad is volatile (it is lost on reboot). Measurement and
  similarity scripts live in tools/, reviewed screenshots in
  docs/screenshots/; nothing in the repo depends on the scratchpad.

## Licensing

- All first-party code is Apache-2.0.
- Every source file starts with an SPDX header, e.g. for Rust:
  `// SPDX-License-Identifier: Apache-2.0`
- The repo root has `LICENSE` (full Apache-2.0 text) and `NOTICE`.

## Originality (Smithay examples)

- Smithay's example compositors (smallvil, anvil) and the Smithay
  documentation may be read and cloned as learning material, to
  understand how a feature works.
- Do not copy code from them: no pasting, no line-by-line translation,
  no renaming variables of copied code, and no reproducing their module
  structure and function breakdown.
- Method: read the relevant example, close it, then write the
  implementation from your own understanding of what is needed. Design
  sash-wm's module structure yourself. Do not keep the example open
  while writing.
- If something ends up closely following an example, say so, rewrite
  it, or (if it is truly adapted) keep the MIT notice on that file and
  list it in NOTICE.
- Each milestone report includes a code-similarity check of
  sash-wm/src against smallvil and anvil.
- The similarity reference is pinned (owner, after M13b): Smithay
  v0.7.0's commit and a hash of the smallvil and anvil sources are
  recorded in tools/similarity/, verified on every run, and printed with
  the scores.

## Toolchain and target compatibility

- Rust: a recent stable toolchain, pinned to an exact version in
  `rust-toolchain.toml`. Edition 2024. Update it deliberately (see README).
- Smithay: stay on the 0.7.0 release from crates.io (not git master).
- Debian 13 trixie ships glibc 2.41, Mesa 25.0.7, systemd 257,
  libwayland 1.23, xkbcommon 1.7, libinput 1.28. Compatibility is proven by
  building in a `debian:trixie` container with the same pinned toolchain;
  report any library-version problem found there.
- Release binary glibc floor (owner, after M15): measured on the release
  binary built in the debian:trixie container (the shipped binary).
  Hard limit GLIBC_2.41 (what trixie ships); currently GLIBC_2.39
  (`pidfd_spawnp`, `pidfd_getpid` from Rust std process spawning). Any
  rise is a reported, visible change, never silent. A release build on
  the development host is a development artifact: tools/check-release.sh
  reports its floor (the host's newer glibc can version symbols newer,
  e.g. acosf at 2.43 on glibc 2.44) but only the trixie value can fail
  the check.
- Dependency licenses are checked with `cargo deny check` (`deny.toml`).
  A dependency outside the allowed list is reported to the owner, never
  allowed on my own.

## Screenshots and measurements

- Screenshots come only from sash-wm's own offscreen capture (debug
  builds): `SASH_CAPTURE_DIR=<dir>` in the environment, then
  `kill -USR1 <pid>` writes `<dir>/sash-wm-capture-<n>.png`. It re-renders
  the current output offscreen and never reads the host screen (works
  while the nested window is hidden). Every image is looked at before it
  is used. Never capture the host screen.
- Busy-client runs report a frame-interval histogram, not only render
  time.

## Milestone routine

- GitHub's ci.yml is off (owner, 2026-12-23): untracked and in .gitignore, kept locally.
- After each milestone: build/clippy/fmt/test output, trixie container
  build, push `main` to the private remote, then STOP for approval.
- tools/check-all.sh (owner, after M15): fmt, clippy and tests in all
  three configurations, cargo deny, the release check, check-clients,
  similarity with the pinned references, and a summary of passed,
  skipped and failed per step. It must pass before every tag (owner,
  after M15b step 1): the whole script, never a hand-picked set of
  checks. A git pre-push
  hook script lives in tools/ (installed by hand, never automatically).
- The fresh-clone step (owner, after M17 E1) uses the same runner
  output as tools/check-all.sh, so its counts match: tools/fresh-clone.sh
  clones the pushed main into a new directory and runs
  tools/check-all.sh there.
- A tag is moved only by the owner: if a re-run on the tagged commit
  differs from the report, the owner is told and the tag stays.
