<!-- SPDX-License-Identifier: Apache-2.0 -->
# Sash: step 1–3 report and compositor plan

## Context
New project (empty dir). Step 1 (CLAUDE.md, LICENSE, NOTICE) is done. Steps 2–3 =
research + plan only. No compositor code until the owner approves (step 4).

## Step 1: done
- `CLAUDE.md`: all rules from the brief, plus toolchain, milestone-routine, frame-callback and settings sections.
- `LICENSE`: canonical Apache-2.0 text from apache.org (202 lines, sha256 cfc7749b…d30).
- `NOTICE`: "Sash / Copyright 2026 The Sash Authors". Holder confirmed by the owner.

## Step 2: research findings
**Smithay**
- Latest release: **0.7.0** (2025-06-24), MSRV 1.80.1. Nothing newer on crates.io (checked API + `cargo search`).
- Git master is active (commits through 2026-10-20) but now needs **rust 1.87 / edition 2024**, so master can't build on trixie. We pin the 0.7.0 release.
- License MIT, which works with an Apache-2.0 project.
- anvil (v0.7.0) layout: `main.rs` (picks `--winit` / `--x11` / `--tty-udev`), `state.rs` (AnvilState + all protocol handler impls),
  `winit.rs` / `x11.rs` / `udev.rs` (one file per backend: event loop + render loop), `input_handler.rs`, `focus.rs`,
  `render.rs`, `drawing.rs`, `cursor.rs`, `shell/{mod,xdg,x11,grabs,element,ssd}.rs`.
  Backends are gated by cargo features (`winit`, `x11`, `udev`, `xwayland`, `egl`).
- `smallvil` in the same repo is a minimal winit-only compositor. It's the better reference for M1–M2.

**Toolchain / Debian 13 (checked via ftp-master madison today)**
- Trixie now ships rustc **1.85.1** (13.7 point release), libc6 2.41, mesa 25.0.7, systemd 257.13,
  libwayland 1.23.1, xkbcommon 1.7.0, libinput 1.28.1, libdrm 2.4.124, libseat 0.9.1, pixman 0.44.0.
- This machine has rustc 1.99.1, wayland 1.26, xkbcommon 1.13, libinput 1.32, mesa 26.2.5, systemd 262. All are newer than trixie, so "builds here" does not mean "builds on trixie".
- Compatibility is proven by building in a `debian:trixie` container with the same pinned toolchain; library-version problems found there get reported.

**Pacman packages (all already installed)**
rustup, gcc, pkgconf, wayland, libxkbcommon, mesa + libglvnd (EGL/GBM), libinput, systemd-libs (libudev),
seatd (libseat), libdrm, pixman, xorg-xwayland. Test clients `foot` and `wayland-utils` (provides `wayland-info`) are installed, plus `grim` for screenshots.
kitty is installed and works as a client.

**Nested under Hyprland (0.56.2 here)**
- Smithay's winit backend opens as an ordinary Wayland client window on Hyprland (`WAYLAND_DISPLAY=wayland-1`), using EGL/GLES.
- sash-wm creates its own socket (e.g. `wayland-2`) and logs it. Clients are launched with that socket:
  `WAYLAND_DISPLAY=wayland-2 foot`.
- Optional: a Hyprland window rule to float the nested window. I'll check the exact syntax for 0.56 at that point.

## Step 3: plan

### Workspace layout
```
sash/
  Cargo.toml          # [workspace] resolver="3", edition 2024
  rust-toolchain.toml # pinned recent stable (1.99.1)
  CLAUDE.md LICENSE NOTICE README.md .gitignore
  sash-wm/            # bin; smithay = { version="0.7.0", default-features=false,
                      #   features=["backend_winit","desktop","wayland_frontend"] }
                      #   DRM features are added at M7
    src/main.rs state.rs backend/winit.rs layout/{mod.rs,bsp.rs,floating.rs} input.rs
  sash-ui/            # lib stub only (SPDX header + empty lib.rs) until "later"
```
- Each source file starts with `// SPDX-License-Identifier: Apache-2.0`.

### Dev loop
- Build and check: `cargo build`, `cargo clippy --all-targets -- -D warnings`, `cargo fmt --check`, `cargo test` (pinned toolchain).
- Run nested: `RUST_LOG=sash_wm=debug cargo run -p sash-wm`. If `WAYLAND_DISPLAY` is set, it runs nested (winit). The tty backend comes at M7.
- Test clients: `WAYLAND_DISPLAY=<socket> foot | kitty | wayland-info`.
- Before each milestone sign-off: a `debian:trixie` container build (podman, same toolchain via rustup) to prove it builds against trixie libraries.
- After each milestone: push `main` to the private remote.

### Milestones (compositor only, no visual effects)
- **M0 Skeleton.** Done.
- **M1 Nested window.** Done (tag `m1`).
- **M2 One client window.** Done (tag `m2`). compositor, xdg-shell, shm, seat, output. A client maps and gets keyboard and pointer focus.
  Deviations and findings:
  - `wl_data_device_manager` is advertised (no clipboard logic), because foot refuses to start without it.
  - The EGL swap interval is set to 0 in the nested backend. Smithay leaves it at 1, which gave 30 fps and blocked the event loop for about 17 ms per frame.
  - Negative xdg_toplevel min/max sizes are rejected before Smithay sees them. Smithay 0.7 panics on them in debug builds.
  - Smithay 0.7 does not expose a toplevel's xdg_surface. So a buffer before ack_configure gets `not_constructed` (not `unconfigured_buffer`), and an invalid window geometry is ignored and logged instead of answered with `xdg_surface.invalid_size`.
  - Popups were not handled until M7.
  Proof:
  - An automated test with a small wayland-client test client that connects, maps an xdg_toplevel, and checks for keyboard and pointer focus events. Running foot by hand is extra.
  - An automated hidden-window test: hide the host window, check that a `wl_display.sync` roundtrip is still served, unhide, and check that exactly one frame follows.
  - Frame-callback policy (CLAUDE.md): no frame callbacks to clients while the output is not presenting; requests are still served.
- **M3 BSP tiling.** Done (tag `m3`). Design rules are in CLAUDE.md ("BSP tiling (M3)", "Keybinds"). Summary: one `Layout` trait. The BSP tree is a plain data structure that is independent of window mode, so M4 reuses it unchanged:
  - The tree holds every window on the monitor. Each window has a mode flag (tiled or floating).
  - Geometry is computed only over tiled leaves.
  - Focus moves and swaps use a minimal hardcoded keybind set.

  - New window splits the focused leaf along its longer side, ratio 0.5, new window second and focused; integer geometry (first child floor, second the remainder). Changed after stage C run 1 (owner, rule A): the tiled window under the pointer is split, otherwise the focused one. After m9c: a pointer that has not moved since startup counts as no pointer; a parked pointer deciding keybind spawns and the repeated cutting of one area are documented behaviour; the alternative "pointer only if it moved in the last few seconds" is recorded, not built.
  - Close: sibling takes the parent's place; focus to the most recently focused window in that subtree.
  - Focus move and swap by direction (nearest overlapping neighbour, ties by most recently focused, no wrap). Swap keeps the tree structure.
  - Min/max size hints ignored while tiled (known limit). No gaps, borders, resize keybinds or workspaces.
  - Resize sync: one batch of configures; until a client commits at the new size, its last buffer is drawn at the new origin, clipped to the new rectangle.
  - Layout keeps updating while the output is hidden.
  - Minimal keybinds (mod = Alt nested, Super on DRM): mod+Return foot (debug builds only), mod+Q close, mod+H/J/K/L focus, mod+Shift+H/J/K/L swap, mod+Shift+E quit.
  - Owner decisions: square leaf splits side by side; focus follows a swapped window; focus ties without history go by position; tiled states in configures; unmap leaves the tree and re-inserts on remap; dialogs tile until M4.

  Proof:
  - Unit tests on the tree: open, close, swap, focus movement; rectangles cover the output exactly with no overlap; every window in exactly one leaf. Placeholder leaves (M4) take no space, and removing a placeholder lets its sibling take the parent's place.
  - Property tests (proptest) over random open/close/swap/focus sequences on random output sizes, same invariants.
  - Headless integration tests: three clients get the right configure sizes; closing the middle one refills the output; swap changes positions; focus follows the keybinds; the layout updates while the output is hidden.
  - Edge cases: one pixel of remainder, a very small output, closing the last window, closing a window with an unacked configure.
  - Implementation notes:
    - A toplevel enters the tree on its initial commit, so its initial configure already carries the tile size. It is drawn from its first buffer. It leaves the tree on unmap or destroy.
    - Tiles on outputs too small to give every window a pixel can be 0 wide or high. They are configured as 1 (0 would mean "client chooses") and are not reachable by focus moves.
  - Resize transactions (owner decision: not now; revisit after M4 with the floating checklist; the ~150 ms timeout would be a constant, never a setting): Keep showing the old arrangement until every affected client has committed a buffer for its new configure, or a timeout (about 150 ms) passes; then switch in one frame. Clients that miss the timeout fall back to the clip rule. This removes the frame where windows show stale or partly empty content at their new tiles, at the cost of up to one timeout of latency.
  - Screenshots of three tiled foot windows, before and after a swap. Startup, frame time with 3 clients, layout time after a keybind, idle RAM and CPU.
- **M4 Floating.** Done (tag `m4`). Manual checklist: docs/floating-checklist.md. Rules are in CLAUDE.md ("Floating (M4)", "Keybinds"). Summary:
  - Forced floating (dialogs, min == max), re-checked per commit; per-monitor default mode (tiled at start, debug toggle); float-all / tile-all; lossless toggling; placement (client size, center, cascade 32 px, wrap); floating above tiled, unclipped, 64 px visible per axis; z-order and click-to-focus; mod+drag move (floats tiled windows on press) and 3x3-grid resize; client move/resize requests; 40 px keyboard move/resize; hold-to-cycle mod+Tab.
  - Measurements: frame time and a frame-interval histogram during a drag and a resize, pointer-event-to-frame latency, time of toggle / float-all / tile-all, idle RAM and CPU with 3 windows. Real pointer drags need uinput/ydotool privileges, so they are measured only where no extra privilege is needed.
  - Deliverable: docs/floating-checklist.md, a manual checklist for how floating feels.
  - Implementation notes:
    - The `Layout` trait now has set_area / insert(hint) / remove / contains / rects; focus and history moved to `MonitorLayout`.
    - Every window keeps a leaf in the BSP tree; floating and forced-floating windows are placeholders.
  - Open item (no work): frame pacing in the nested backend. Render intervals spread from about 8 to 25 ms around a 16.9 ms mean, because sash-wm renders when both the host's frame callback and a client commit have arrived. The host's presentation timing is not visible from inside; measuring it needs presentation feedback from the host.
  Original M4 notes:
  - **Modes and placement:**
    - Per-window tiled/floating state, behind the same `Layout` trait.
    - The existing per-monitor default mode decides how new windows start.
    - Bulk actions per monitor: float all and tile all, each with a keybind in the minimal hardcoded set.
    - Toggling is lossless. When a window floats, it keeps its leaf in the tree as a placeholder and its sibling takes the freed space. Geometry is computed over tiled leaves only. Re-tiling returns the window to its leaf. Each window remembers its last floating rectangle. Float-all starts from the current tiled rectangles; tile-all restores the tree.
    - Placement rules: client size hints, cascade or center, stay on output.
    - Dialogs, transients (xdg parent) and fixed-size windows (min == max) float and center over their parent. They carry a separate "forced floating" flag; tile-all never touches them.
    - A new window opened while the default mode is floating gets a placeholder leaf next to the focused leaf. Placeholders take no space, so nothing else moves.
    - Closing a floating window removes its placeholder; its sibling takes the parent's place.
    - Splash windows only exist as an X11 window type, so that rule takes effect when XWayland arrives.
  - **Move and resize:** mouse and keyboard, from any edge or corner. Min/max sizes respected.
  - **Stacking:** raise on focus; floating windows always above tiled ones.

  Proof:
  - Unit tests for lossless toggling: tile, float-all, tile-all returns the identical tree and rectangles.
  - Unit tests for changes while floating: float a window, open a new window, close the old sibling, re-tile.
  - Unit test: closing a floating window removes its placeholder and its sibling takes the parent's place.
  - Unit test: tile-all leaves forced-floating windows floating.
  - Unit test: a new window while the default mode is floating gets a placeholder next to the focused leaf, and no tiled rectangle changes.
  - Unit test: the output size changes between float and re-tile. The tree structure stays identical and the rectangles are recomputed for the new size.
  - Definition of "identical tree" in these tests: if nothing changed while windows floated, the tree after re-tiling is identical to the tree before floating, compared as structure, split directions, split ratios (exact fractions since M6, so a tiled resize before floating survives the round trip), window per leaf, and resulting rectangles. If the tree changed while floating (windows opened or closed), the expected tree is the tree before floating with exactly those edits applied the way they would apply with every window tiled:
    - A new window splits the focused tiled leaf (with rule A: the tiled leaf under the pointer, if any).
    - A closed window's leaf is removed and its sibling takes the parent's place.
    - The placeholder keeps its position relative to the surviving nodes. If its sibling closed, the placeholder takes the parent's place.
    - Re-tiling must produce exactly that tree and its rectangles.
    - "Identical rectangles" assumes the output size is unchanged. If the output size changed, only the structure must be identical, and the rectangles are recomputed.
  - Unit tests for placement geometry.
  - A written manual checklist for how floating feels.
  - Frame time measured during a window drag.
- **M5 Snapping and fullscreen.** Done, pending approval. Manual checklist: docs/floating-checklist.md section 10. Rules are in CLAUDE.md ("Snapping and fullscreen (M5)"). Step 0, a separate commit first: debug-only offscreen capture (below), used for all screenshots from now on.
  - Constants (owner tunes after trying): corner trigger 64 px from two edges; edge trigger 8 px; edge-snap threshold 12 px; preview fill #0A84FF at 30% alpha, 2 px border at 80% alpha.
  - Maximize vs fullscreen: until layer-shell exists both fill the whole output. Once an exclusive zone exists (panel), maximize will fill the output minus exclusive zones, fullscreen still the whole output.
  - Keybind state table (mod+arrow), approved by the owner; updated by the owner, 2026-12-20 (the quarter cells marked *):

    | From \ key   | Left        | Right       | Up          | Down        |
    |--------------|-------------|-------------|-------------|-------------|
    | unsnapped    | left half   | right half  | fullscreen zone | nothing |
    | left half    | bottom-left | right half  | top-left    | restore     |
    | right half   | left half   | bottom-right| top-right   | restore     |
    | top-left     | left half * | top-right   | fullscreen zone | bottom-left * |
    | top-right    | top-left    | right half *| fullscreen zone | bottom-right * |
    | bottom-left  | left half * | bottom-right| top-left    | left half   |
    | bottom-right | bottom-left | right half *| top-right   | right half  |
    | fullscreen zone | left half | right half | nothing    | restore     |

    - Every zone is reachable: L (Left), R (Right), full (Up), TL (L, Up), TR (R, Up), BL (L, Left), BR (R, Right).
    - Repeated Down always ends at restore: top quarter -> bottom quarter -> half -> restore; bottom quarter -> half -> restore; half -> restore; full -> restore (at most three presses).
    - Inside quarters, Right/Left between the two quarters of a row and Up from a bottom quarter move spatially; Down from a top quarter goes to the quarter below. The arrow toward the side edge a quarter already touches takes that whole side (the half); from a half, the arrow toward the edge it already touches goes to that side's bottom quarter (Up already goes to the top quarter). Before 2026-12-20 a quarter's side-edge arrow did nothing and Down from a top quarter went to the half. Mouse snapping is unchanged.
    - "Restore" = the pre-snap floating rectangle. mod+arrows do not clash with mod+H/J/K/L (focus), mod+Shift+H/J/K/L (swap) or mod+Ctrl+H/J/K/L (move).
- **Previous M5 notes (snapping):**
  - Snap zones are defined as data, with seven defaults: top edge = fullscreen, left half, right half, and the four corners.
  - Every snap zone has a keybind.
  - Windows also snap to neighbouring windows.
  - Proof: unit tests for snapping geometry, and frame time during a drag with snapping active.
- **M6 Tiled resize and the full keybind table.** Done, pending approval. Keybinds: docs/keybinds.md (generated). Manual checklist: docs/floating-checklist.md section 11. Rules are in CLAUDE.md ("Tiled resize (M6)", "Debug-only tools", "Keybinds").
  - Step 0, a separate commit first: debug-only synthetic input (unix socket, mode 0600, same handlers as the backend), never in release builds; used for scripted drag, resize and snap runs so frame times during real drags are measured. Release builds ignore SIGUSR1.
  - Tiled resize: split ratios as exact fractions; keys and mod+right-drag move the split on the resized side; 64 px minimum tile; output-boundary edges do nothing; lossless toggling keeps ratios; live resize with configures batched per frame.
  - "Identical tree" now also compares split ratios (exactly, as fractions).
  - Full keybind table as data, docs/keybinds.md generated and checked by a test, duplicate-chord test.
  - Tests: ratio math, property tests with tiled resizes (coverage, 64 px minimum), integration (keyboard and scripted mouse resize, output-boundary drag, lossless toggle and output resize keep ratios), edge cases (close during resize, hidden output during resize).
  - Measure: frame time and interval histograms during a scripted floating drag, a snap drag with the overlay and a tiled resize; ratio update and rectangle recompute time; idle with 3 windows.
- **M7 xdg popups.** Done, pending approval. Manual checklist: docs/floating-checklist.md section 12. Rules and owner decisions are in CLAUDE.md ("Popups (M7)").
  - xdg_popup and xdg_positioner (anchor, gravity, offset, size, slide/flip/resize per axis), reposition, nested popups, tooltips and grabbed popups, on tiled, floating, snapped and fullscreen windows. Smithay's documented popup support is used.
  - Placement constrained to the output; popups draw directly above their parent (popups of tiled windows above every tile), unclipped, follow it, and receive pointer input outside the parent's tile. Reactive popups are re-constrained when the parent or output changes; on an output resize non-reactive popups are dismissed.
  - Grabs: keyboard focus to the popup; a click outside dismisses the chain innermost first and is not delivered; focus returns to the parent. Every keybind and mod+drag start dismisses the target window's chain first, except keyboard resize and mod+right-drag resize (popups follow) and the debug default-mode toggle.
  - Lifetime and errors per protocol: parent unmap or destroy dismisses; not_the_topmost_popup on out-of-order destroy; an invalid grab dismisses.
  - Subsurfaces: investigate and report only (drawing and pointer input with a real client); build a fix only if it is a few lines. Result: drawn and routed already (Firefox renders through a subsurface; a headless test covers pointer input on subsurfaces of windows and popups); no fix needed.
  - Tests: positioner math (every anchor/gravity, offsets, each adjustment alone and together, protocol order, popup larger than the output, reposition); property tests (inside the output when the adjustments allow it, deterministic, earlier invariants); headless integration (configure position, click-outside dismissal, nested dismissal order, following a moved/snapped/resized parent, parent unmap, out-of-order destroy, invalid grab serial, keybind dismissal, tooltip without focus, pointer input outside the tile, reposition); edge cases (parent unmapped, client disconnect with an open chain, hidden output, output resize, fixed-size parent at the output edge). A real client with menus: pavucontrol (installed).
  - Manual checklist: a popups section in docs/floating-checklist.md.
  - Measure with synthetic input: frame times and intervals with a popup chain open while the parent moves; popup placement and render cost; idle RAM and CPU with 3 windows and an open menu.
- **M8 linux-dmabuf and cursor-shape.** Done, pending approval. Manual checklist: docs/floating-checklist.md section 13. Rules are in CLAUDE.md ("linux-dmabuf and cursor-shape (M8)").
  - Investigation first, in a docs-only commit: Smithay 0.7.0's dmabuf support (feedback v4: main device, tranches, formats, modifiers), import into GLES, what the nested winit backend can offer, what the NVIDIA driver imports; explicit sync (Smithay, NVIDIA, Hyprland), report only; cursor handling today (nested and DRM) and what wp_cursor_shape_v1 needs.
  - zwp_linux_dmabuf_v1 at the highest version Smithay supports, feedback from the renderer's importable formats; only verified formats and modifiers advertised; import on attach; protocol errors or the failed event on failure, never a panic; limits as constants (listed here after the investigation).
  - dmabuf buffers on the same render paths as shm (clipping, floating, popups, snap preview); frame callbacks and release per protocol.
  - wp_cursor_shape_manager_v1; nested: the shape goes to the host window's cursor through winit; client cursor surfaces keep working. No settings. No explicit sync without approval.
  - Tests: headless params errors with a fake format table (duplicate plane, missing plane, bad dimensions, unsupported format, modifier mismatch, create before all planes, destroy after create_immed; the server survives, a new client connects); ignored GPU tests importing a real dmabuf and sampling pixels through the capture path; property tests mixing dmabuf and shm windows and popups; edge cases (disconnect with a dmabuf attached, destroyed before commit, resize with different buffer sizes, a dmabuf popup, cursor shape without pointer focus).
  - By hand (throwaway profiles): kitty and foot on the GPU, Firefox with a local animated page (no network), pavucontrol. Compare with M7: drag frame times and intervals, stale content (configure to first buffer at the new size) for foot, pavucontrol and Firefox, idle RAM and CPU. Manual checklist: a dmabuf section in docs/floating-checklist.md.
  - Remeasure stale content during resizes with a heavier client (browser) once dmabuf exists, before deciding on resize transactions.
  - Docs only: the M9 plan (docs/m9-plan.md), with safe testing on the owner's daily NVIDIA machine.
  - Investigation results: docs/m8-investigation.md. Limits (constants): 4 planes per dmabuf (Smithay's MAX_PLANES); at most 16384 x 16384.
- **M8.1 Quarter snapping.** Done, pending approval. Manual checklist: docs/floating-checklist.md section 14. Rules are in CLAUDE.md ("Quarter snapping (M8.1)").
  - First a report of what exists: the mod+arrow state table and how each quarter is reached by mouse and keyboard, with a test or screenshot for each.
  - mod+Y / mod+U / mod+B / mod+N snap to the top-left / top-right / bottom-left / bottom-right quarter from any state except fullscreen (ignored); a tiled window floats first; the current quarter's chord does nothing; arrows unchanged; four new keybind table rows.
  - Tests: unit (every chord from every state, exact rectangles on odd and tiny outputs, pre-snap restore), property (chords in the random sequences, M5 invariants), integration (chord on a tiled window with the configure size, from a half, restore with mod+Down, keys never reach clients). Checklist: a quarters section. Offscreen screenshots of all four quarters.
- **M9 DRM/KMS with presentation-time.** Plan: docs/m9-plan.md. Stages A and B done, pending approval (tag m9a). Rules: CLAUDE.md ("DRM/KMS backend, M9 stages A and B").
  - Results (stages A and B): the probe (tools/drm-probe.py) found one GPU (card1, nvidia-drm), HDMI-A-1 at 3440x1440@60 preferred, atomic, a cursor plane up to 256x256, SYNCOBJ_TIMELINE. The VM run (tools/vm/scenario.py, Debian 13 guest, virtio-gpu, Mesa 25.0.7 software rendering) passes 13 of 13 scripted checks. Decisions made in stage B: winit stays the default backend and DRM is chosen with `--backend drm`; named cursor shapes use the built-in arrow on DRM; sash-wm waits up to 10 s (constant) for its session to become active.
  - Stage A (host, read-only): a probe in tools/ listing DRM devices, connectors, modes, planes and plane formats with queries only; no DRM master, no mode set.
  - Stage B (VM only: QEMU/KVM, virtio-gpu, minimal Debian 13 guest, the release binary from the trixie container): Smithay's DRM/KMS path (libseat, udev, libinput, GBM/EGL, atomic modesetting on one connector at its preferred mode, page-flip pacing, presentation-time, hardware cursor with software fallback, VT switching via session pause/resume); modifier Super; mod+Shift+E; VT switches before anything else; debug-only `--exit-after <seconds>`; startup errors restore the display. Input per the owner's decision (fixed defaults, XKB_DEFAULT_* honoured). Hotplug out of scope; unplugging must not crash. Tests without GPU or session: mode selection, the pacing state machine, pause/resume sequences, input device add/remove with fakes; in the VM by script where possible. Measure in the VM (frame intervals under a drag, idle CPU and RAM); VM numbers do not predict NVIDIA hardware.
  - Docs: docs/m9-stage-c.md, the exact checklist for the first run on the real machine.
  - After stage B (owner decisions, rules in CLAUDE.md): the top-edge rule for floating windows; automatic backend selection; a render cap at the nominal refresh when flips are not vblank-paced; same-connector disconnect/reconnect (stop, then clear and modeset at the same mode); tools/stage-c.sh and monitor power-off/on and cable-pull runs in docs/m9-stage-c.md; a VM check that a udev event arrives.
  - After stage C run 1 (owner, tag m9c): debug recording screenshots are outlines by default (`SASH_DEBUG_SCREENSHOTS=full` for contents); rule A for new windows; a frame per pointer motion when sash-wm draws the cursor (merged to one per refresh); pacing classification ignores the first flip after a modeset or resume and needs 3 consecutive short intervals; replay of bundles in the test harness (tools/replay.sh).
  - After m9c (owner): rule A ignores a pointer that has not moved since startup; the recorder logs the cursor path on DRM (plane or composited) and counts plane frames, composited frames and pointer frame requests per second. docs/v1.md keeps its one gate; the owner writes the v1 checklist.
  - M9d (owner, after the first real-hardware bundle, run 4): no frames for pointer motions that leave the clamped position unchanged (drags at a screen edge); udev change events merged into one connector re-check per 200 ms window, after libinput is back on resume; refused page flips around a pause logged quietly and counted; the debug hotkey logs each press and where the bundle went; the replay harness reads stand-in events, has a longer timeout and an unlimited recorder, and the run-4 bundle (cut at 20.0 s, downsampled) is a regression fixture. Open for the owner: focus on open (keys typed between a new window's first commit and its first buffer are lost); skipping re-checks for events about other connectors (needs the uevent's properties, which Smithay 0.7 does not pass on).
  - M9e (owner): focus moves to a new window when it maps, not when it opens (keys before the map go to the old window); timing points around the resume (recorder and debug log); a test that checks the real-hardware replay fixture's contents. Part 2(c) of M9d is not built: revisit with a direct udev monitor (the `udev` crate, already approved through Smithay's udev feature) if the one remaining connector re-check stall after a resume (about 190 ms on NVIDIA) is noticeable. No dependency change.
  - Mode selection rule: approved by the owner after stage B, with TEST_ONLY validation and a fallback chain, placeholder physical sizes, and a debug-only `--mode WxH@R` (rules in CLAUDE.md). Reconnect keeps the previous mode if offered, else the rule (confirmed). Backend selection needs XDG_SESSION_ID, XDG_SEAT and XDG_VTNR. The VM lives in ~/.cache/sash/vm. Tag m9b.
  - Done after stage B, pending approval: the decisions above are built and tested (unit, property and headless tests; the VM scenario passes 16 of 16 checks, including a udev change event with unplug and replug, and tools/stage-c.sh on a guest console). Reconnect when the display no longer offers the mode in use: the mode-selection rule picks one (Claude's decision, to be confirmed).
  - Stage C (first bare-metal run) only with the owner. Explicit sync (wp_linux_drm_syncobj_v1) is decided at that first bare-metal run (owner decision after M8).

Proposals (no work until approved):
- **Offscreen capture (debug builds only).** On SIGUSR1, sash-wm renders the current output once more into an offscreen GLES texture with the same render elements, reads it back and writes a PNG to `$XDG_RUNTIME_DIR/sash-wm-capture-<n>.png`. Screenshots then never touch the host screen and work while the nested window is hidden. Needs a PNG encoder dependency (the `png` crate, MIT OR Apache-2.0), which would be a new dependency to approve.

- **M10 Clipboard and drag and drop.** Done, pending approval (tag m10). Rules: CLAUDE.md ("Clipboard and drag and drop (M10)"). Manual checklist: docs/floating-checklist.md section 15.
  - Results: a 10 MB paste takes 8 ms through the pipe (headless and nested wl-paste) and the event loop is never blocked (its iterations stay at the 2 ms dispatch timeout during the transfer); sash-wm's own pointer-to-frame time during a drag is 6 us p50, 9 us p99 (release, headless); idle with 3 foot windows 0.000% CPU, RSS 121.7 MB (17.7 MB anonymous), PSS 48.2 MB. Found in the by-hand run: Firefox sets the same source as the selection again; sending used_source for it crashed Firefox, so a reused source is accepted (CLAUDE.md). Nested on the owner's NVIDIA desktop, Firefox makes the winit backend lose its EGL context (m9e does the same; not an M10 change), which stopped the nested drag measurement.
  - sash-wm's own wl_data_device_manager (v3), wl_data_source, wl_data_device and wl_data_offer: Smithay 0.7's implementation cannot cap offers per client or rate-limit receive requests.
  - Selection offered only to the keyboard-focused client; receive refused for a client without keyboard focus; the selection ends with its source.
  - Limits (owner): 32 MIME types, 256 bytes per MIME string and 4096 bytes of MIME names per source; 16 live offers per client; 16 receive requests per offer per second (sliding window; beyond, the fd is closed and counted). Ignored and logged, no disconnect.
  - Drag and drop with icon (above everything, hotspot, no pointer focus), copy/move/ask, drop/finish/cancel, Escape and focus keybinds cancel, serial from the implicit grab's press only.
  - Privacy decisions (owner): no wlr-data-control, ext-data-control or other clipboard-manager protocol (any holder reads everything copied); decided later. No primary selection for now (below).
  - Nested: no host clipboard bridge (known limit).
  - Recorder: events without data or MIME names; marker test over every bundle file.
  - Tests: headless copy/paste (small and 10 MB, event-loop latency measured during the transfer), selection replace/clear/source and destination disconnect/focus rules; drags (between windows, to a popup, to nothing, at an edge, Escape, focus keybind, disconnects, icon hotspot, invalid serial); protocol errors; the receive rate (40 pastes over 10 s succeed; 100 in one second get end of file beyond the 16th); property tests with selections and drags keeping every layout invariant; VM copy and paste with wl-clipboard (apt in the guest).
  - By hand (throwaway profiles): foot, pavucontrol, a local Firefox test page (text, an image, a dragged file name). Checklist: docs/floating-checklist.md.
  - Primary selection (zwp_primary_selection_device_manager_v1), pros and cons for a privacy-first desktop. Owner decision (M10): left out for now.
    - For: middle-click paste is a strong habit for terminal and X11 users; foot, Firefox and GTK/Qt apps support it; it needs no keyboard shortcut.
    - Against: every highlighted text becomes readable by the next focused client without any copy action, so text selected only to read it (a password in a terminal, a private message) leaks with one stray middle-click; it doubles the selection state to explain and to protect; it is easy to paste by accident.
    - If built later: the same focus rule as the clipboard (offered only to the keyboard-focused client, no data-control).

- **After M10 (owner):** decisions confirmed (MIME name limits, close/swap/quit cancel a drag, reused sources accepted). New process rule for networked and crash-reporting clients and for clients that show device names (CLAUDE.md, enforced in tools/). Investigate only: the nested window stops drawing once Firefox runs (lost EGL context).
- **Known limit: the clipboard empties when its source closes.** Superseded (owner, 2026-12-20): option 2, widened to one image type, is built ("Clipboard keeping, as built" below). Kept as the record: sash-wm passes the reader's fd to the source client and keeps no copy, so once the copying app closes, there is nothing to paste. Options (none built; owner decides):
  1. Keep as is. For: sash-wm never sees a payload (the M10 rule holds), no memory or privacy cost, the standard Wayland behaviour. Against: copy, close the app, paste gives nothing (surprises users coming from desktops with a clipboard keeper).
  2. A small compositor-side keeper for text only: when the source goes away, sash-wm has already read the text types (bounded size) and serves them itself. For: the common case (copy text, close the app) works with nothing to install. Against: breaks the current rule that sash-wm never reads a payload; the compositor holds copied passwords in its memory (they outlive the app, and a debug build's recorder must be proven never to see them); a read can block or be slow (needs a bounded async reader and limits); MIME choice and size limits become policy.
  3. A separate opt-in clipboard app (a sash-ui client) that copies the selection when its source goes away. For: sash-wm stays payload-free; users who want history opt in; it can show and clear what it keeps (no hidden state). Against: it needs a way to read the selection without keyboard focus, which is exactly the data-control access M10 refused, unless a narrower native Sash protocol grants it to that one first-party app; one more app to build.
  - Investigation (owner asked, 2026-12-20): docs/clipboard-investigation.md. How GNOME (mutter keeps one
    text or image type, read eagerly), KDE (Klipper over data-control), wl-clip-persist, X11, Windows and macOS
    keep the clipboard; why a Wayland keeper must read on every copy (nothing can be read once the source is
    gone). Recommended: sash-wm keeps one text type (else one image type) of each selection, read eagerly through
    non-blocking pipes (text 4 MiB, images 32 MiB, 5 s deadlines), never for sources offering
    x-kde-passwordManagerHint, never file lists, memory only; served once the source has gone. Answered by the
    owner (2026-12-20): option a with all 8 recommended answers; built (below).
- **Clipboard keeping, as built (owner, 2026-12-20).** docs/clipboard-investigation.md option a, the 8 answers as
  recommended. sash-wm/src/data_device/keeper.rs; the swap in data_device/mod.rs; X11 through
  xwayland_clipboard.rs.
  - What is read: at set_selection (also the shell's screenshot selection and an X11 app's CLIPBOARD), one
    type: the first of `text/plain;charset=utf-8`, `text/plain`, `UTF8_STRING` the source offers, else (only
    with no text) the first of `image/png`, `image/jpeg`, `image/webp`, `image/gif`, `image/bmp`. Never read: a
    source offering `x-kde-passwordManagerHint` (presence only, its value is never read); every other type
    (rich text, `text/uri-list`, `x-special/gnome-copied-files`, TIFF, SVG). A Files copy offering paths as text
    keeps that text. Kept text is offered back under the text names the source offered (the same bytes); an
    image under its one type.
  - Constants: text cap 4 MiB, image cap 32 MiB (exactly the cap is kept; one byte more keeps nothing, never a
    cut copy); read deadline 5 s; serve deadline 5 s per reader; 64 KiB read or written per wake-up; one read at
    a time (a new selection or a clear cancels it); 16 copy-time reads per client per second (the M10
    ReceiveRate; every X11 app counts as one client); 4 serves at once (a fifth reader's fd is closed at once).
  - Never blocking: the source's pipe end is non-blocking and a calloop Generic source; a calloop timer holds
    the deadline; serving makes the reader's fd non-blocking and writes it on readiness (an fd that cannot be
    polled, a regular file, is refused). A partial, over-cap, failed or timed-out read keeps nothing; a source
    that goes away before its end of file keeps nothing.
  - The swap: a complete copy waits as the standby of the live selection. When the source is destroyed or its
    client disconnects (`source_gone`), or the X11 owner goes away (`cleared_selection`, also when Xwayland
    exits; X11 cannot tell an owner that quit from one that cleared, so both keep the copy), the standby becomes
    the selection in the same function: the focused client is offered it at once (offers carry a number like
    X11 offers; one counter for both). A new copy or a clear by the focused client drops it.
  - Readers: the M10 rules unchanged: only the focused client is offered it and can read it; 16 live offers per
    client, 16 receives per offer per second. X11: the kept copy is announced to X as the window manager's
    while an X11 window has the keyboard and served into Smithay's pipe (the X11 bridge's shared rate).
  - Memory: each copy lives in its own anonymous private mapping (`mmap` of the cap plus one byte,
    MAP_NORESERVE, through `nix::libc`: no new crate or feature), marked MADV_DONTDUMP; reads go straight into
    it (no other copy); a complete copy gives the unused tail back (`munmap`). Dropping it (replaced, cleared,
    superseded, at exit) zeroes it (`fill(0)` and a compiler fence, before munmap). A paste still being
    written holds its copy until it ends (at most 5 s). Never on disk; no history; no setting.
  - Lock: kept while locked and offered to nobody (focus is nobody's); after unlocking the focused client is
    offered it again.
  - Recorder: `selection_kept` (reason `complete` when read, `takeover` when it becomes the selection) and
    `selection_not_kept` (reason `hint`, `type`, `size`, `timeout`, `gone`, `rate`, `replaced`, `error`); debug
    log lines with the same words; never MIME names, sizes or bytes.
  - Tests (sash-wm/src/tests/clipboard_keep.rs, xwayland.rs, clipboard_props.rs, record.rs, keeper.rs): copy,
    quit, paste for text (both names) and an image; text wins over an image; the never-kept cases (the source is
    never asked); caps (over keeps nothing, the source still serves its whole copy while alive; exactly the cap
    is kept; a source writing forever is cut at the cap); a source that never writes or never closes (deadline);
    one dying mid-copy; replaced and cleared copies dropped; the rate (16 started, 4 refused at a fixed clock);
    1000 copies in a second (16 reads started, 984 refused; event-loop iterations p99 about 1 ms, max 1.2 ms);
    a 32 MiB copy read and served (about 15 ms each; iterations max 2 ms, the harness's dispatch timeout); the
    reader limits (MAX_SERVES, the serve deadline, focus); the lock; an X11 copy kept after the X11 app quits and
    a kept copy pasted into X11 (real Xwayland); property tests (one selection at most, a standby only beside a
    live source, no kept copy after a clear; and the type choice); the buffer is zeroed after a wipe; the M10
    marker test covers kept text and image bytes and checks the keeper's events carry only a reason.
  - Known limits: the copy can be swapped out like any memory (no mlock); X11 image copies make Smithay look up
    the type's atom with a synchronous request to Xwayland (as an X11 paste already did); a source writing its
    whole copy and exiting in the same instant can lose the copy if sash-wm sees the disconnect before the end
    of file; rich text and file lists end with their app; images over 32 MiB and text over 4 MiB end with their
    app; an X11 owner clearing CLIPBOARD on purpose is treated like one that quit.
- **M11 Cursor themes and xdg-decoration: investigate and propose first.** Rules: CLAUDE.md ("Cursor themes, xdg-decoration (M11)"). Report: docs/m11-investigation.md. No implementation; waiting for the owner.
  - Nested window going blank: the swap fails (Smithay recreates the EGL window surface, eglCreateWindowSurface gives EGL_BAD_ALLOC, reported as "context lost") in about half the runs with GPU Firefox, also before M10; the nested backend then never draws again. Neither backend recreates its renderer; a recovery rule is proposed.
  - Cursor themes: proposal: the system's Adwaita (Debian adwaita-icon-theme 48.1, CC-BY-SA-3.0 or LGPL-3, all 36 shapes, sizes 24 to 96), not bundled, size 24, built-in arrow as fallback, xcursor 0.3.11 as a direct dependency (to approve) or an own parser.
  - xdg-decoration: recommendation (4) built as 3b: server-side mode for every client that supports it, sash-wm draws a bar (maximize, close) only on floating windows; sash-ui apps client-side later.
  - M12 effects: themes before or with M12, usable area and z-order with bars, one text stack.
- **M11a Cursor themes and renderer recovery.** Done, pending approval (tag m11a). Results: all 36 Adwaita shapes load at size 24 and fit both cursor planes; the VM (no Adwaita installed) draws the built-in arrow; the VM's recovery checks pass (a lost context rebuilds and frames go on; failing swaps and stopped flips end in a clean exit with the console back; no watchdog during a 4 s VT switch or an unplug); the GPU rebuild test redraws shm and dmabuf windows and a cursor surface identically; the nested Firefox failure happened once in 6 runs and recovered (rebuilt, 162 frames after it). Rules: CLAUDE.md ("Cursor themes (M11a, owner)", "Renderer recovery (M11a, owner)").
  - Cursor themes: Adwaita from /usr/share/icons, size 24, xcursor 0.3.11 direct, debug-only XCURSOR_THEME/XCURSOR_SIZE, fallback to the built-in arrow, animated shapes only while shown. Debian .deb Depends: adwaita-icon-theme (trixie 48.1-1 ships /usr/share/icons/Adwaita/cursors).
  - Recovery: retry on a timer (0.5, 1, 2 s), rebuild the renderer once after 3 failures or a context loss, then a clean exit; a 2 s flip watchdog; debug-only fault injection (SASH_DEBUG_FAIL_SWAPS, SASH_DEBUG_CONTEXT_LOST, SASH_DEBUG_STOP_FLIPS).
  - The nested Firefox failure is reproduced once more with the m11a build under the owner's limits (CLAUDE.md).
  - Proposal only (owner): compare cursor sizes 24 and 32 by eye on the real hardware; cursor size may join the closed settings list later as an accessibility option. Nothing is built for it.
- **After M11a (owner):** a cap of 3 renderer rebuilds per 60 s (then a clean exit); adwaita-icon-theme in the VM guest and a VM check of the theme path; tools/stage-c.sh --firefox through start_firefox.
- **M11b Server-side decorations.** Done, accepted by the owner (tag m11b). Results: tests 302 debug, 297 release, 327 with debug-record; the VM scenario 36/36 (foot negotiates server_side on DRM, a bar drag moves it, the close button closes it; Adwaita loads in the guest). Measured (release, headless GPU, 800x600, 10 overlapping windows): full frame p50 557 us with bars vs 377 us with the border only; hit test p50 1 us; bar-drag frame p50 536 us, p99 2.0 ms. Consequence to confirm: the 1 px border also lies on the output edges, so the last pixel row/column is decoration, not the client's. Rules, as built: Rules: CLAUDE.md ("Decorations (M11b, owner)"): server_side for every negotiating client; floating windows a 32 px bar (close, maximize on the left) and a 1 px border, tiled windows the border only, fullscreen neither; bar and border part of the outer rectangle; resize zones (6 px, 16x16 corners) with resize cursors, on tiled windows moving the split; no pointer events to clients over the decorations; one configure batch per mode change; outline screenshots show bar and border.
- **After M11b (owner):** no border and no resize zone on edges that lie on the output boundary for tiles, snapped and maximized windows (interior edges keep both; plain floating windows keep all four borders); a test that the 8 px snap bands still trigger at the true output edge. Known UX question, kept for now: maximize then restore from a snapped half returns to the pre-snap rectangle, not to the half.
- **M12 Layer-shell, trust model, text stack: investigation.** Done, waiting for the owner: docs/m12-investigation.md. Summary:
  - Smithay 0.7 gives layer-shell v4 (the protocol is at v5: no exclusive_edge); sash-wm writes its own arrangement (Smithay's LayerMap treats corner, parallel and all-edge exclusive zones against the protocol, uses the mode size and does not clamp).
  - The layout gets a usable area: tiles, snap zones and maximize use it; fullscreen keeps the output; snap triggers stay at the true output edge; reservations capped (proposal: half the output per axis). Open for the owner: borders against a panel; keybinds while a layer surface holds the keyboard.
  - Trust: privileged globals (layer-shell, session lock, virtual keyboard, input method, capture) only for clients sash-wm spawns with WAYLAND_SOCKET, hidden from all others; idle-inhibit for everyone while visible. No setting.
  - Text: cosmic-text 0.19 (MIT OR Apache-2.0; harfrust, skrifa, fontdb, swash), CPU masks in an atlas, DejaVu from /usr/share/fonts; a `text` feature of sash-ui that sash-wm uses without client code. About 20 crates to approve; size and time to be measured first.
  - Plan: M13a trust and spawning, M13b layer-shell, M14 text stack, M15 window titles, M16 dock and launcher.
- **M12 accepted by the owner.** Decisions in CLAUDE.md ("Trust and spawning (M13a, owner)", "Layer-shell (owner, after M12; built in M13b)", "Text stack (owner, after M12; built in M14)"). Order: M13a, M13b, M14.
- **M13a Trust and spawning.** Done, pending approval (tag m13a). Results: tests 308 debug, 303 release, 333 with debug-record (5 new end-to-end trust tests with real processes; a mutation check, the stand-in made visible to all, fails 3 of them); the VM scenario 36/36; the release check proves the stand-in is in the test binary and in no sash-wm binary. Docs: docs/trust.md. The mechanism only: a spawner in sash-wm starts a client on a socket pair it created (WAYLAND_SOCKET) and marks that connection privileged; a global filter hides privileged globals from every other client; a test-only stand-in privileged protocol proves it (never in a release build). Tests: normal, spawned, a spawned client's child, a client claiming anything, connection close, restart, failures; property tests unchanged. Not started: M13b.
- **M13a accepted by the owner.** Follow-ups first, in their own commit (rules in CLAUDE.md, "Trust and spawning"): docs/trust.md on who holds privilege (the descriptor's holder; only trusted code is spawned; a compiled-in list of root-owned absolute paths, never PATH or the environment, from M16); tests that a privileged client's own descriptor passed in an fd-taking request never becomes a connection; resource limits as constants, each logged (open connections, binds per connection, unread events per client), with tests for thousands of connections and binds and a client that never reads. Built: 256 open connections on the public socket (refused beyond), 1024 global binds per connection (no_memory error beyond), 4096 bytes of unread events per client (wayland-backend's fixed value; changing it needs wayland-sys, a new crate; the client is cut off, detected and logged through a duplicate of each connection). Not bounded: other objects of a live connection (no hook in wayland-backend 0.3; freed on close). Table in docs/trust.md.
- **M13b Layer-shell**, privileged global, in three steps with a report and STOP after each (rules in CLAUDE.md, "Layer-shell"): 1. the arranger, usable area with the cap, stacking order (pure code, unit and property tests); 2. the usable area wired into the layout and border rules (property tests with random panels); 3. the protocol with a test-only privileged client, keyboard modes and the keybind rule, popups, errors; standard checks, tag m13b. Owner decisions after M13a: a fullscreen window is above the top layer and below the overlay layer; reservations apply in mapping order and a later one that breaks the cap is ignored.
  - Step 1 done, pending approval: `sash-wm/src/layout/layers.rs`, pure (no Smithay types). Placement per the protocol text: anchors (edge, corner, opposite edges, none), margins on anchored edges only, size 0 stretches between anchors, a size larger than the room is cut to it, nothing negative. A positive zone reserves from one edge only for one-edge and three-edge anchors; corners, opposite edges, all four and none reserve nothing. The zone includes the margin (protocol: "The exclusive zone includes the margin"; Sway adds the margin on top, so a Sway-style client would overlap its panel by its margin). Zone 0 is placed in the usable area, -1 (any negative) against the output. Reservations in mapping order, each inside what earlier ones left; one breaking the cap (half per axis, 640x360 floor on the axis it shrinks) is ignored and returned for logging. Stacking table: background, its popups, bottom, its popups, windows, top, its popups, fullscreen, overlay, its popups, drag icon, cursor; within a layer, later-mapped above. Tests: 14 unit, 5 property (3000 cases each): cap and non-negativity, only reserving anchors reserve, input order irrelevant, a new panel never moves an old reserving one, stacking stable under removal. Mutation (cap check always true): 4 tests fail. Not wired into anything yet (step 2).
  - Step 1 accepted by the owner, with follow-up A. Protocol reading kept: "The exclusive zone includes the margin." (wlr-layer-shell-unstable-v1 XML, interface version 5, request set_margin.)
  - **Rule for first-party panels (owner):** a first-party panel (dock, launcher bar, M16) sets its exclusive zone to its visible size plus its margin on the anchored edge, so windows start right after the panel's visible edge, as they would under Sway's reading.
  - Step 2 (owner, after step 1): the usable area wired into tiling, snap zones, maximize, the 64 px rule, the top-edge rule and the border rules; plus: a floating window pushed down by a new top panel stays there when the panel goes (recorded); snapped and maximized windows follow the usable area, fullscreen keeps the whole output; the 64 px rule counts pixels inside the usable area; a panel change in the same frame as an output resize gives one layout update and one configure batch; bars and borders inside the usable area, a panel edge keeps its border, a tiled window's panel edge has no resize zone, a floating window's has. Property tests with random panels mixed with every earlier operation. Report, STOP, no tag.
  - Step 2 done, pending approval. `MonitorLayout` keeps the output and the usable area (`set_geometry(output, usable)`, one update for both). Tiles, snap zones, maximize, the 64 px rule and the top-edge rule use the usable area; fullscreen (and the fixed-size backdrop) the whole output; snap triggers, decoration hit-testing and popup constraints the output. Borders: only the true output boundary removes one. Resize zones: a tile has none on the usable area's boundary (no zone against a panel); a snapped or maximized window (also a maximized tile) keeps its zone against a panel. The compositor keeps the output and its layer surfaces and applies both in one call (`set_output_and_layers`: one layout update, one configure batch); `set_layer_surfaces` is what step 3's protocol code calls; an ignored reservation is logged once (warn). Recorded: a floating window pushed down by a new top panel is not moved back when the panel goes. Tests: 5 unit (monitor.rs), 3 end to end (tests/usable_area.rs: snap triggers at the true edge with a panel, maximize vs fullscreen sizes, one configure for a resize plus a panel change), property tests with panels appearing, changing and disappearing (alone and together with an output resize) among every earlier operation, a property test for windows already floating under a new top panel, and one that a combined update depends only on the final output and panels. check_invariants gained: everything but fullscreen inside the usable area, fullscreen covers the output, border edges checked against the output directly, zone rules for tiles and floating windows. Mutations (borders against the usable area; floating windows clamped to the output): all 4 layout property tests fail.
  - Step 2 accepted by the owner. Decision: a tiled window (maximized too) has no resize zone on the usable area's boundary; a snapped or maximized floating window keeps it, and a resize from it unsnaps the window, keeping its rectangle.
  - Step 3 (owner, rules in CLAUDE.md, "Layer-shell"): the protocol at v4 as a privileged global; test-only client proven absent from release binaries; a test per error case, only the offender disconnected; a zone that does not apply is zero and destroying a mapped surface unmaps it (owner: per the protocol, not errors); limits 16 per client, 32 per output, namespace 128 bytes, refused with `closed` and logged; frame callbacks by the existing rule; shm and dmabuf; keyboard: none / on_demand on click / exclusive on top and overlay when mapped, top-most layer then newest, focus handed back on close, exclusive on bottom and background like on_demand; window keybinds blocked while an exclusive surface holds the keyboard, global ones work; layer popups, input regions, output assignment; recorder events with namespace and sizes, no contents; a test panel with zone = visible size plus margin. Standard checks, tag m13b, STOP.
  - Step 3 done (tag m13b). `sash-wm/src/layer_shell.rs`: zwlr_layer_shell_v1 v4 with the privileged filter (`trust::privileged_only`), binds counted; commits configure, map (a buffer after an acked configure) and unmap (a null buffer; the next commit gets a new configure); placement and the usable area through `layout::layers` (mapped surfaces in mapping order; unmapped ones are placed after them so they move nothing until mapped); a client buffer of another size than configured is centered on an axis anchored to both edges or neither. Drawing and hit-testing by STACKING: overlay above everything but the drag icon and cursor, top above windows and below a fullscreen window (and hidden by it), bottom and background below windows, popups above their layer; input regions honoured. Keyboard and keybinds as in CLAUDE.md; mod+click bindings do nothing under an exclusive surface either; a blocked key is still kept from clients. Layer popups: xdg_popup without a parent waits for layer_surface.get_popup, then the M7 code places it against the output. Output assignment: null or sash-wm's output; another is refused with `closed`. Errors: Smithay's (invalid size, anchor, layer, keyboard mode, role, ack serial, a buffer before the first ack), plus a second layer surface on one wl_surface (`invalid_surface_state`, sash-wm). Limits: 16 per client, 32 per output, namespace 128 bytes: `closed`, logged. Frame callbacks with the windows' (only while presenting). Tests (tests/layer_shell.rs, 13, privileged clients over an in-process privileged connection): visibility and a guessed bind; the first-party panel rule; a panel over a floating window; none and on_demand; exclusive order; keybinds blocked; a surface closing while mod+Q is held; every error case (only the offender disconnected); what the protocol allows (zone that does not apply, destroying a mapped surface or its wl_surface, unmap and remap, a client gone mid-frame); limits; frame callbacks and dmabuf; popups, input regions and output assignment; recorder events (debug-record). Release check: the test client's marker is in the test binary and in no sash-wm binary. The test client needs wayland-protocols-wlr's `client` feature (dev-dependency; the crate was already in the tree: Cargo.lock only lists it under sash-wm, no new crate).
  - Step 3 checks: tests 356 debug, 351 release, 382 with debug-record; clippy and fmt clean in all three; cargo deny ok; release check ok; glibc floor GLIBC_2.39 (unchanged); SPDX ok; check-clients ok; trixie container build ok; VM scenario 36/36; fresh clone passes all three. Similarity (copydetect, Smithay v0.7.0 re-downloaded, the scratchpad having been cleared): layer_shell.rs 1.8% smallvil / 3.0% anvil, layout/layers.rs 0.4% / 0.6%, limits.rs - / 5.6%, tests/layer_shell.rs 0.5% / 0.8%; only grab.rs is above 40% (68.8% vs smallvil's move_grab.rs; unchanged since M5; 65.6% against the earlier reference copy).
- **M13b accepted by the owner.** Decisions: layer-shell in the CLAUDE.md protocol list; similarity reference pinned by hash (tools/similarity/), verified and printed on every run, and the grab.rs 65.6% / 68.8% difference explained.
  - Known limits (owner): a layer surface remapped after an unmap without waiting for the new configure is accepted (first-party clients only use layer-shell). An output that goes away has no test yet; REQUIRED in the multi-monitor milestone, together with monitor unplug and DPMS-off (the output stays and layer surfaces are not closed while the monitor sleeps).
  - Similarity runs pinned (tools/similarity/pinned.py, reference.sh, requirements.txt): the reference is Smithay v0.7.0 at commit a166cf4c94b5aedc332a65aa1dd753e8148829c3, its smallvil and anvil sources hashed (sha256 787f07fc...cfe0 over 27 files), fetched by reference.sh, verified and printed by summary.py on every run (a changed file is refused); copydetect 0.5.0 and pygments 2.21.0 are checked. The 65.6% (M13a) and 68.8% (M13b) for grab.rs did not come from two different reference copies: both were the same commit, and grab.rs has not changed since M5. copydetect 0.5.0 fingerprints with Python's built-in hash(), which is randomized per process, so each run sampled different fingerprints (three runs of the same files gave 65.8%, 65.6%, 66.2%; earlier reports ranged further). pinned.py replaces that hash with blake2b, so runs are identical; the pinned result for grab.rs is 63.1% against smallvil's move_grab.rs and 47.9% against anvil's grabs.rs.
- **M14 Text stack** (rules in CLAUDE.md, "Text stack"): two steps with a STOP after each. Step 1: measure cosmic-text and its crates in a throwaway crate outside the repository (licences, crate count, MSRV, avoidable features; binary size, load time, shape and rasterise time at scales 1, 1.5, 2, cache memory, first use; Danish, accents, CJK, emoji, colour emoji), state the known limits, compare fontdue / ab_glyph / swash, propose the API and crate layout; no code in the repository. Step 2 after approval: build sash-text with its tests, fuzz target, timing and memory, standard checks, tag m14. M15 is not started.
  - Step 1 done, waiting for the owner: docs/m14-text-measurement.md. cosmic-text 0.19.0 adds 27 crates (licences ok; cargo deny advisories FAIL: ttf-parser unmaintained, RUSTSEC-2026-0192, through fontdb) and +2.45 MB stripped to sash-wm; a 40-char title at 13 px: cold 64-75 µs, warm 13 µs, first use 0.49 ms; glyph cache unbounded (5.8 MiB for 20 000 CJK glyphs at scale 1); emoji fall to DejaVu Sans before Noto Color Emoji in its order. swash alone: 6 crates, no advisory, +1.64 MB, cold 28-37 µs, warm 4 µs. Proposal: swash alone behind sash-text's own API (one line, fallback by charmap, ellipsis, LRU cache with a byte cap, ARGB8888 output, colour emoji kept), Manrope embedded with its OFL.txt next to it; bidi not reordered, no IME, no vertical text, grayscale anti-aliasing only.
  - Step 1 accepted by the owner. Decisions (CLAUDE.md, "Text stack"): swash alone behind sash-text's API, no deny exceptions; colour emoji, fallback order a constant with Noto Color Emoji before DejaVu Sans; Manrope embedded with OFL.txt beside it, in NOTICE, installed with the .deb once packaging exists; a long-running stable proptest; constants 4 MiB cache (all scales, LRU), 1024 bytes / 256 glyphs, 8 fallback fonts; right-to-left drawn but not reordered; the font size a constant compared on hardware (13, 14, 15 px); fallback goldens in the trixie container, visibly skipped elsewhere.
  - Step 2 done (tag m14). sash-text (workspace member, Apache-2.0): swash 0.2.10 alone behind its own API (`TextStack::line`, `TextStack::draw`, `ClientText`, `Style`, `Line`, `Image`); Manrope embedded with fonts/OFL.txt and fonts/README.md (source, hashes), NOTICE lists it. New crates in Cargo.lock: swash 0.2.10, skrifa 0.44.0, read-fonts 0.41.0, font-types 0.12.7, zeno 0.3.3, yazi 0.2.2 (cargo deny passes, no exceptions). Maintenance (crates.io, 2026-11-05): swash 0.2.10 released 2026-07-17 and the newest, no MSRV declared (builds with 1.99.1); skrifa, read-fonts, font-types: googlefonts/fontations, MSRV 1.85, active (skrifa 0.49 and read-fonts 0.46 released 2026-10-21; swash pins the older ones); zeno 0.3.3 (2025-05-08) and yazi 0.2.2 (2026-11-01), both by swash's author, no MSRV declared.
    - Constants: CACHE_BYTES 4 MiB over all scales (LRU, glyphs of the line being drawn pinned, shared images outlive eviction), MAX_TEXT_BYTES 1024, MAX_GLYPHS 256, MAX_FALLBACK 8 (7 used), UI_SIZE 13 (to compare at 13/14/15 on hardware), MAX_SIZE 256, MAX_SCALE 4. Fallback order (constant, tested): Noto Sans, Noto Sans Hebrew, Noto Sans Arabic, Noto Sans Devanagari, Noto Sans CJK (face 0, JP), Noto Color Emoji, DejaVu Sans; emoji clusters (not ASCII) try Noto Color Emoji first. Weights 400 and 500: instances of the one variable file's wght axis (200-800); both render (goldens latin-w400/w500, 500 darker).
    - Client text: lossy UTF-8, controls to spaces, bidi embeddings/overrides/isolates removed, cut at 1024 bytes (input beyond 1028 bytes never read), no Debug or Display (tested with a trait probe). Default-ignorable characters (zero-width space, joiners, BOM, variation selectors) never pull in a fallback font and draw nothing when a font lacks them.
    - Found and fixed by the tests: the image now covers all ink as well as the advance box (`Image::origin`; a leading "j" at large sizes was clipped); the cache unpins a draw's glyphs when the draw ends (it could stay over its cap); a swash 0.2.10 bug: a multiple substitution that deletes a glyph computes `0 - 1` (Noto Color Emoji with "aa🇩🇩" + ZWJ): correct when it wraps (release), a panic with overflow checks, so the workspace sets overflow-checks = false for swash in the dev profile; panics inside swash are also caught (the line becomes an ellipsis, a glyph empty). The recorder's state.json listed app ids: removed (owner, M14: client text never reaches the recorder); a sash-wm test now proves titles and app ids reach no bundle file, screenshot or log (trace level).
    - Right-to-left, measured (the report test, images looked at): swash's shaper puts each Hebrew or Arabic run in visual order, digits inside it stay "123", "Files - קובץ.txt" reads correctly; Arabic letters come out joined (to be confirmed by a reader). Not done: the Unicode bidi algorithm (paragraph direction always left-to-right, no bracket mirroring, no reordering of runs). So "drawn but not reordered" is not quite the truth: runs are reordered, paragraphs are not. Devanagari: conjuncts and the i-matra look right.
    - Tests: sash-text 5 unit (cache LRU, eviction never frees a glyph in use, a line larger than the cache, Manrope's axis, ink inside the image: a 300-case property), 6 golden (Latin, Danish, accents at scales 1, 1.5, 2; weights 400 and 500; CJK and emoji in trixie; the RTL and Devanagari report), 12 API tests (no Debug/Display, fallback order, truncation at every byte position, the ellipsis at every width, zero-width and combining, caps, controls and overrides, determinism, odd sizes, a 200-case property on any input, the swash regression); goldens tolerance: same size, all but 0.5% of pixels within 2 per channel, none beyond 32 (the trixie and the host run give identical images). Long run (stable proptest, one stack so the cache fills and evicts): 197 120 cases in 600 s, no failure, cache at 4 149 979 bytes. Mutation (eviction ignoring the pin): the in-use test fails.
    - Timing and memory (release, trixie, Manrope + the fallback fonts): first use 0.25 ms; loading every fallback file 2.1 ms (read into memory when first needed); 40-char title at 13 px, shape + draw: scale 1 cold 53 µs warm 17 µs, 1.5: 65 / 24 µs, 2: 80 / 34 µs; 1000 distinct Latin titles: cache 5 / 7 / 11 KiB at scale 1 / 1.5 / 2; 1000 titles of 20 distinct CJK glyphs: cache held at the 4 MiB cap, heap +25 MB of which about 20 MB is the Noto Sans CJK file read into memory (memory-mapping it would need nix's mman feature or a new crate; owner decision).
    - Checks: tests 356 + 22 sash-text debug, 351 + 22 release, 383 + 22 with debug-record; clippy (workspace) and fmt clean; cargo deny ok, no new exceptions; release check ok; glibc floor GLIBC_2.39 (unchanged); SPDX ok; check-clients ok; trixie container build ok; VM scenario 36/36; fresh clone passes all three. Similarity (pinned reference, deterministic): sash-wm unchanged (grab.rs 63.1% the only one above 40%); sash-text at most 10.6% (untrusted.rs against anvil's element.rs), most files 0%.
    - tools/text-goldens.sh runs sash-text's tests in debian:trixie with the trixie fonts (--bless, --report DIR, --long S, --bench); fallback tests elsewhere print "skipped: font not installed" (visible with --nocapture; libtest on stable has no skipped state, so they count as passed).
- **M14 accepted by the owner.** Done after it: sash-text/tests/golden.rs has its own runner (harness = false) that prints every skipped case with its reason and a separate count ("2 passed, 5 skipped, 0 failed" on a host without the Noto fonts); the swash regression moved there too. A release-build test forces a panic inside swash's shaping callback (test-only switch) and checks the line becomes an ellipsis and the next line shapes normally. The replay fixture vm-drm-20261102 (recorded 2026-11-02, its state.json listed the app id "foot" of two windows) was deleted with its replay test; a new test checks that no file of any fixture contains an app id or a title; nvidia-run4-20261103 holds neither. Decisions (CLAUDE.md, "Text stack"): fonts are not memory-mapped (known cost below); the release panic strategy is unwind (Cargo's default, unchanged) and a release-build test proves a swash panic is caught; the golden runner lists skipped goldens; the right-to-left wording corrected; pre-fix recorder bundles removed from the fixtures.
  - **Known cost: fonts read into memory.** The fallback files are read whole when first needed; Noto Sans CJK alone is 19.5 MB (about 20 MB of heap once any CJK character is shown). Reconsider memory-mapping only when RAM matters more than this, and then only with: nix's `mman` feature (no new crate), MAP_PRIVATE read-only mappings, files from root-owned font directories only (a user-writable file could be truncated under us), reading into memory as the fallback when mapping fails, and a plan for SIGBUS (a mapped file truncated while in use kills the process unless the signal is handled).
- **M15 Window titles in the bars** (rules in CLAUDE.md, "Window titles (M15, owner)"): sash-wm uses sash-text; untrusted titles as client text, never logged or recorded; floating windows only (tiled windows show no title: known limit); title after the buttons, 12 px padding, ellipsis; Manrope 13 px, focused 500 at 92%, unfocused 400 at 55%; SASH_DEBUG_FONT_PX in debug builds only; scale through the API; redraw coalesced (once per frame, at most 20 shapings per second per window); tests, goldens, VM check, measurements; tag m15, STOP. M16 is not started.
  - M15 done (tag m15). sash-wm/src/titles.rs: the title from xdg_toplevel.set_title kept as sash-text's ClientText (never logged or recorded; app_id never a fallback; no title: an empty bar); `Decoration::title_rect` (layout/decor.rs): the bar after the buttons, TITLE_PADDING 12 on both sides, part of the bar for hit-testing (the drag handle). Drawing: `Sash::bar_title` shapes (13 px, sash_text::UI_SIZE; SASH_DEBUG_FONT_PX in debug builds only, proven absent from release) and draws white at 92% (focused, weight 500) or 55% (unfocused, 400), cut with an ellipsis to the title area by `Line::fit` (new in sash-text: re-cuts a shaped line without shaping), into a MemoryRenderBuffer above the bar fill, the line box centred in the bar. Shaping: a new title at most 20 times a second per window and only while a frame is drawn (the rest coalesced, the last title wins, a timer brings it in); a focus change reshapes at once; a width change re-cuts without shaping. The harness calls the same `bar_title` for every window each frame (it draws nothing else).
    - Contrast on #2C2C2E: unfocused 5.34:1 (above WCAG AA, 4.5:1, for normal text), focused 12.03:1 (printed by the contrast test).
    - Tests: decor unit (title area, hit = bar, narrow widths); titles (goldens of whole bars composed on the CPU as a frame draws them: Latin, Danish, accents, empty, a long title with its ellipsis, unfocused, Latin at scale 1.5 and 2; CJK and emoji at 1, 1.5, 2 in trixie, ignored elsewhere and listed as ignored; truncation at every width 60 to 520 px: ink stays after the buttons' padding and before the right padding; focus: alpha 235 against 140 and more ink at 500; contrast; untrusted titles (invalid UTF-8, zero-width only, controls, 100 000 Ø, combining piles) never panic; the title follows the client while dragged, snapped and maximized, none while fullscreen, empty after an empty title, app_id never shown; the title area starts a move; title spam). The leak test now floats a decorated window and waits for its title to be drawn in the bar before writing the bundle. Every layout invariant check also checks the title area (property tests). Replay fixtures match.
    - Measured: bar title redraw (release, host): new title 16.4 µs (shape and draw), width change 9.7 µs (cut and draw), unchanged 40 ns, medians of 200; the GPU upload of the small buffer is extra. Title spam: 20 000 titles in 2.0 s (9 999/s): 41 shapings and 41 frames in 2.2 s, server thread CPU below one tick (CLK_TCK 100) in a release build (3% in a debug build). Binary size: release sash-wm 12 204 544 -> 14 466 952 B (+2.26 MB), stripped 8 063 520 -> 10 011 712 B (+1.95 MB, Manrope's 165 KB included).
    - VM (DRM, 1280x800, trixie release and recording builds): 38/38. New: 17g, foot's title "foot" is drawn after the buttons (94 bright pixels in the title area, none in the padding; screendump looked at) and the recorder's outline screenshot has one colour in that area (no text); 17h, idle 30 s with 10 windows: floating with bars and titles 0 ticks, VmRSS 146 272 kB (RssAnon 66 816 kB); tiled, no bars, 0 ticks, VmRSS 149 448 kB (RssAnon 69 604 kB): no measurable cost at idle.
    - Checks: tests 365 + 18 sash-text debug, 360 + 18 release, 392 + 18 debug-record (sash-text: 6 unit, 10 API; goldens 2 passed and 5 listed as skipped on the host, 7 passed in trixie); clippy (workspace) and fmt clean; cargo deny ok; release check ok (SASH_DEBUG_FONT_PX absent); SPDX ok; check-clients ok; trixie build ok; similarity (pinned): titles.rs at most 5.7% (anvil's input_handler.rs), grab.rs 63.1% the only one above 40%.
    - Found by the fresh-clone run: a window whose first title was empty and that had no bar before never had its empty title marked as shaped (a test waited forever, 1 in 15 runs); fixed (an empty title is shaped like any other, to nothing), 25 runs clean. The VM run and the trixie goldens ran just before this one-line fix, which touches only the empty-title path.
    - glibc: the release binary built on the development host (glibc 2.44) needs GLIBC_2.43 for acosf (zeno, swash's rasteriser, through sash-text): the host's glibc gave acosf a new symbol version. The release binary built in the debian:trixie container (the one that ships and runs in the VM) still needs GLIBC_2.39 at most (acosf@GLIBC_2.2.5). Nothing changed; owner decision: take the floor check from the trixie build.
- **M15 accepted by the owner.** Decisions: the glibc floor is measured on the trixie container build (hard limit 2.41, now 2.39; the host build is reported only); a re-run of every check on the exact commit tagged m15 (the tag moves only with the owner); every new M15 test run 200 times; tools/check-all.sh and a pre-push hook script (not installed automatically), run before every tag.
  - Re-run on the exact commit tagged m15 (f5ef978, a separate worktree): fmt, clippy and tests in all three configurations as reported (365 / 360 / 392 sash-wm, sash-text 6 + 10, goldens 2 passed and 5 skipped on the host), cargo deny ok, release check ok (re-run after the verification script set an empty CARGO_TARGET_DIR for it), check-clients ok, SPDX ok, similarity identical (grab.rs 63.1%), trixie goldens 7 passed and both bar goldens ok, trixie build ok with glibc floor GLIBC_2.39, VM 38/38 with the same title check (94 bright pixels, 1 colour in the outline) and idle numbers within 0.5% of the report. Nothing differs; the tag stays.
  - Every new M15 test 200 times (on m15, debug build, tests in parallel): titles:: (8 tests), the decor title test, no_fixture_holds_client_text, titles_and_app_ids_never_reach_a_bundle, a_panic_inside_swash_becomes_an_ellipsis: 0 failures each; bars_with_cjk_and_emoji in the trixie container: 200 runs, 0 failures. No race found (the one found by the fresh clone was fixed before the tag).
  - tools/check-all.sh (fmt, clippy and tests in the three configurations, cargo deny, the release check, check-clients, similarity against ~/.cache/sash/similarity; a summary with passed / skipped / failed per step, the skipped goldens listed, the glibc floors shown) and tools/pre-push (runs it; installed by hand). A deliberate fmt error gives "FAILED fmt" and exit 1. tools/check-release.sh now reports the host release build's glibc floor and fails only if the trixie build (from the VM's ISO, or SASH_TRIXIE_RELEASE) needs more than GLIBC_2.41.
- **M15b Gaps** (rules in CLAUDE.md, "Gaps (M15b, owner)"): inner gaps of 8 px between tiles and snapped windows (floor on left/top, remainder on right/bottom), none at the usable area's edges; layout rectangles exact, visible rectangles inset; SASH_DEBUG_GAP_PX in debug builds only; a gap belongs to nothing. Step 1: geometry in the layout and the compositor (configures, drawing, borders, zones, hit-testing), property tests, replay, outline screenshots; report, STOP before step 2.
  - Step 1 done, waiting for the owner. `MonitorLayout` keeps a gap (0 for a bare layout; the compositor sets GAP = 8, or SASH_DEBUG_GAP_PX 0 to 64 in debug builds, proven absent from release) and `inset(rect)`: on edges inside the usable area, floor(gap / 2) on the left and top, the rest on the right and bottom, never below 1 px. `shown_rect`, `stacking` and so configures, drawing, borders, decoration hit-testing, resize zones and `window_at` use the visible rectangle of tiles and snapped windows; maximized, plain floating and fullscreen windows are untouched; `rect_of`, `tile_at` (rule A), every layout operation and the tiles' coverage use the exact layout rectangles. A tile floated by a drag or float-all starts at its layout rectangle (as before; it grows by the half gaps it had), and the snap preview shows the zone's exact rectangle: both left as they were for step 2. The gap goes into the recorder's layout events; a replay sets it and does not compare it (bundles without it replay at 0, the gap they had).
    - Tests: monitor unit (the 8 and 7 px split, the usable-area edge, snapped, maximized, floating, fullscreen, a 9x9 output with a 64 px gap, zones and hits); every invariant check verifies each gapped window's inset edge by edge and that adjacent tiles are exactly `gap` apart; property tests draw a random gap (0, 8, 1 to 64) and change it among every earlier operation; end to end (tests/gaps.rs): configure sizes 395 x 600 for two tiles, the gap belongs to nothing (no pointer focus, a click there focuses nothing and reaches no client), rule A unchanged in the gap, snapped / maximized / floating / fullscreen, a zone press inside the visible edge moves the split; the outline screenshot shows the background between two tiles. The harness starts at gap 0 so the tests written before gaps keep their exact numbers. Replay fixtures still match. Mutation (no inset): 7 tests fail, the property tests among them.
  - Step 1 accepted by the owner. Step 2 decisions (CLAUDE.md, "Gaps" and "Rounded corners"): floating a tile starts from its visible rectangle (tile-all still restores the exact tree); the snap preview shows the visible rectangle; a drag-and-drop over a gap targets the tile it belongs to (position clamped to its surface); the corner rule (rounded unless both edges are on the usable area's boundary) is an open visual question for hardware; tools/check-all.sh must pass before every tag. Rounded corners: an SDF mask in a shader for every server-side-decorated window (tiled too) and its subsurfaces, the border ring and bar clipped by the same shape, radius 10 px (SASH_DEBUG_RADIUS_PX in debug builds only), cut-off corners fall through to what is below, zones still work; a pure-Rust reference for goldens, GPU tests against it; render time with and without rounding; the DRM scanout question; tag m15b.
  - Step 2 done, waiting for the owner. Gap follow-ups (commit 45722fc): a tile floats from its visible rectangle (drag, float-all, keybind; tile-all restores the exact tree), the snap preview shows the visible rectangle, a drag-and-drop over a gap targets the tile it belongs to with the position clamped into its surface. Rounded corners: `layout/shape.rs` is the pure CPU reference (a signed-distance rectangle with a radius per corner, coverage clamp(0.5 - d, 0, 1) at the pixel centre, the 1 px ring between the edge and the border width inside it); `MonitorLayout::shape` gives it for windows with server-side decorations, tiled and floating, not fullscreen, with the corner rule (square where both edges lie on the usable area's boundary). `rounded.rs` holds the two GLSL programs that compute the same thing, compiled once per GL context (a rebuilt renderer compiles them again): a texture program set around each surface's draw with Smithay's `override_default_tex_program` (the toplevel and its subsurfaces, shm and dmabuf, tiled ones also cropped to the tile), and a pixel program for the ring and the shape-clipped bar and hover fills. Popups, layer surfaces, the drag icon and the cursor are not masked. Opaque regions lose the corner squares. Hit-testing: a cut-off corner falls through (`window_at`), the corner's resize zone works inside the shape. RADIUS = 10; SASH_DEBUG_RADIUS_PX 0 to 64 in debug builds only, proven absent from release. Known limit: buffers with a transform (wl_surface.set_buffer_transform) are drawn square.
    - Tests: CPU goldens at scales 1, 1.5 and 2 (src/tests/fixtures/rounded), four-corner symmetry, ring continuity (no seams), the ring only on bordered edges; the corner rule with a panel, gaps, every tile corner, maximized, snapped halves and quarters, floating, fullscreen, client-side and radius 0; cut-off corners and corner zones end to end. GPU (ignored without a GPU): the corners of a shm and a dmabuf window against the CPU reference at the three scales (worst difference 0.92, 1.08 and 0.93 of 255 over 1014, 2400 and 4056 pixels), and the same frame after a renderer rebuild.
    - Measured (headless GPU, release, 10 overlapping floating windows with bars, 300 frames each, alternated twice): full frame p50 638-661 us square, 479 us rounded (p95 2083-2118 and 1818-1823 us); one ring element replaces four border strips. Damage-tracked hover frames the same.
    - DRM scan-out: DrmCompositor with FrameFlags::DEFAULT (primary, overlay and cursor planes). A fullscreen window is square, keeps its buffer and can still be scanned out directly; a rounded window offers no buffer to a plane (its corners need the shader), so it is always composited; windows with client-side decorations are unchanged. Not checked on hardware.
  - Accepted by the owner (tag m15b). Recorded after M15b (owner):
    - Known limit: a window whose buffer has a transform (wl_surface.set_buffer_transform) is drawn square.
    - Open visual question for hardware: the corner rule (a corner is square only where both of its edges lie on the usable area's boundary), judged by eye by the owner.
    - The DRM scan-out claims above come from reading the code, not from hardware: whether a fullscreen window is really scanned out directly, and that rounded windows are always composited, are not verified on hardware.
    - Render time at three resolutions (owner, after M15b; reported, nothing fixed). `gpu_rounded_cost_by_resolution` (src/tests/gpu.rs, ignored without a GPU): headless EGL on the only GPU (NVIDIA, renderD128), release build, ten overlapping floating windows with bars (each 45% x 43% of the output, cascaded by 1/20 of it), every frame drawn whole (a new damage tracker) and waited for on the GPU, 300 frames per run, square and rounded alternated twice; two separate runs. Budget at 240 Hz: 4.17 ms.

      | Output | Corners | p50 | p95 | p99 |
      |---|---|---|---|---|
      | 5120x1440 | square | 786-818 us | 2252-2331 us | 2847-3305 us |
      | 5120x1440 | rounded | 722-734 us | 2035-2171 us | 2485-2659 us |
      | 3840x1080 | square | 724-742 us | 2226-2342 us | 2699-3152 us |
      | 3840x1080 | rounded | 611-622 us | 1955-2024 us | 2398-2666 us |
      | 1920x1080 | square | 696-714 us | 2213-2270 us | 2453-3163 us |
      | 1920x1080 | rounded | 535-543 us | 1912-1977 us | 2126-2402 us |

      - Every p99 is inside the budget (the worst, 3305 us, is 79% of it). The largest single frame of each run was its first (the shm uploads: 14.6 and 15.3 ms at 5120x1440, square, the first run); after it the maximum was 3.9 ms.
      - The time barely grows with the pixel count (3.6 times the pixels of 1920x1080 cost 1.1 to 1.35 times its p50), so a fixed per-frame cost (building the elements, the GPU wait) dominates, not the fill rate; not split further.
      - Not included: the DRM commit and page flip, client buffer uploads after the first frame (the buffers are static), and real client content.
- **M16 Shell and sash-ui: investigate and propose** (rules in CLAUDE.md, "Shell and sash-ui (M16, owner)"): no code in the repository; report in docs/m16-investigation.md (A. sash-ui architecture, B. accessibility and input methods, C. launching and the shell's data, D. the dock's right zone, E. a milestone plan), then STOP and ask. M17 is not started.
  - Investigation done, waiting for the owner (docs/m16-investigation.md). Proposals:
    - **Drawing:** CPU drawing with tiny-skia into shm through smithay-client-toolkit 0.21.1. Measured: a full 5120x1440 page is 1.4 ms to draw plus 2.0 ms for the RGBA to BGRA swap, so sash-wm should advertise wl_shm ABGR8888. Redraws only on change, with damage; idle 0 frames.
    - **Toolkit internals:** a hand-written layout; theme tokens; logical state never waits for animation.
    - **Accessibility:** the semantic tree and focus model built now. The AccessKit adapter (+4.0 MB, 103 crates, measured) is a known limit dated before the v1 gates. The IME is a known limit dated with the IME trust question.
    - **Keyboard and contrast:** keyboard navigation rules from day one; contrast constraints from the computed ratios.
    - **Icons:** WhiteSur dropped (GPL-3.0, not in Debian). Instead, a first-party symbolic set, hicolor, then adwaita-icon-theme, and resvg.
    - **App data:** our own .desktop parser; "Recent" lists launched apps only.
    - **Launching:** the dock launches apps itself (no shell, setsid, allow-listed environment, descriptors closed, signals reset).
    - **Running windows:** Smithay's ext-foreign-toplevel-list behind the privileged filter, a small native window protocol (state; activate, close) and xdg-activation.
    - **Right zone:** the clock first; zbus later for power, network, notifications and the tray.
    - **Steps:** E1 to E7, from the first layer-surface draw to the launcher.
    - Eleven questions are listed at the top of the report.
- **M16 accepted by the owner.** Decisions (rules in CLAUDE.md, "Shell and sash-ui (M17, owner, after M16)"): binary names sash-<role> with plain display names (sash-shell: the dock and launcher in one process; later sash-settings); sash-wm restarts sash-shell with a backoff and a cap, plus a recovery keybind (both proposed with E6); a debug-only environment override of the fixed program list; CPU drawing with tiny-skia, damage-limited, idle 0 frames, wl_shm ABGR8888 in sash-wm; smithay-client-toolkit 0.21.1 behind sash-ui's wrapper; accessibility hooks (roles, labels, states, focus) from day one, AccessKit decided before Settings, a candidate v1 gate; no IME in v1, dead keys and compose in text fields; Lucide or Tabler icons for the chrome, hicolor and the system's Adwaita at runtime, resvg, WhiteSur dropped as default; the dock starts apps (no shell, clean environment, setsid, descriptors closed, signals reset, reaped, Exec field codes, xdg-activation); the standard read-only window list plus a native Sash protocol (XML in the repository, versioned, fuzzed server side), both privileged; zbus later after an investigation, the first dock with the clock only, power through /usr/bin/systemctl (confirmation for power off and reboot); recents as the last 20 launched app ids with timestamps in a 0600 file under ~/.local/state/sash/, with a clear action; contrast rules with a failing test; running states by shape with accessible names.
  - **smithay-client-toolkit:** 0.21.1 (2026-07-23), MIT, MSRV 1.86 (the pinned toolchain is newer), maintained in the Smithay organisation alongside Smithay itself; compatible with wayland-client 0.31 and wayland-protocols 0.32 already in the tree. It lacks fractional-scale, viewporter and text-input-v3 helpers (sash-ui binds those through wayland-protocols when needed).
  - **Tests reaching sash-wm (owner, M17):** sash-wm takes sash-ui as a dev-dependency only; sash-ui's test clients run in the harness on in-process privileged connections. tools/check-release.sh checks that `cargo tree -p sash-wm -e normal,build` holds no sash-ui and no client-only crate sash-wm does not already use, and that the features of shared crates in normal builds are unchanged.
  - **Window list protocol:** Smithay 0.7.0 offers ext-foreign-toplevel-list-v1 only (`smithay::wayland::foreign_toplevel_list`, `ForeignToplevelListState::new_with_filter`, checked in its source): read-only handles with title, app_id and a unique identifier. It has no wlr-foreign-toplevel-management (bindings exist in wayland-protocols-wlr 0.3, no Smithay helper), so the actions (focus, close) and the state go into the native Sash protocol.
  - **Required test, E6:** sash-shell started as a real process through spawn_privileged gets the privileged globals; an app it starts gets none (the in-process connection skips the real spawner).
  - **Proposal (owner decides, not built): a terminal when the shell is dead in a release build.**
    - A. A release keybind starts a terminal from a compiled-in list of root-owned absolute paths (for example /usr/bin/foot, then Debian's /usr/bin/x-terminal-emulator link, checked root-owned after resolving), as an ordinary unprivileged client (WAYLAND_DISPLAY only, the dock's clean environment). Always available, not only while the shell is dead: one rule, testable. For: recovery without a console. Against: a third-party program on the fixed list (unprivileged).
    - B. The same, but only after the restart cap was hit. For: the terminal stays out of normal use. Against: a mode that is hard to reach and test.
    - C. No terminal: the recovery keybind restarts the shell, and a text console (Ctrl+Alt+F2, handled by the session) is the last resort. For: nothing to build. Against: a console login is unfriendly.
    - Recommendation: A, with the chord proposed with E6.
- **M17 sash-ui, E1 and E2** (rules in CLAUDE.md, "Shell and sash-ui (M17, owner, after M16)"): a report and a STOP after each, tags m17a and m17b. E1: the sash-ui skeleton, a test-only privileged layer-surface panel drawing a rectangle and text, shm, damage-limited upload, idle 0 frames, ABGR8888 in sash-wm, goldens, upload cost at the panel size and full screen. E2: layout, label, icon, button, focus model, accessible names, contrast tests, keyboard navigation, the 180 ms animation. E3 is not started.
  - **E1 done, accepted by the owner (tag m17a).** sash-ui's skeleton: `geometry` (integer rectangles), `damage` (a region of at most 8 rectangles, collapsing to its bounds), `canvas` (tiny-skia 0.11.4 into premultiplied RGBA, which is wl_shm ABGR8888 in memory; fills and sash-text images, clipped to one rectangle), `panel` (a layer-shell surface through smithay-client-toolkit 0.21.1, no SCTK type in the API). Drawing: `damage` only marks; the next `dispatch` draws everything marked in one frame, at most one frame in flight (frame callbacks), each buffer remembers what it missed (buffer age), the compositor gets only the new damage (`damage_buffer`); at most 3 buffers, 2 in practice; buffer scale 1. sash-wm advertises wl_shm ABGR8888 (`state.rs`).
    - Tests: sash-ui (golden of a rectangle and Danish text, exact rectangles, nothing outside the clip, property tests: any damage redrawn over a full draw keeps the pixels, a region never loses a pixel); sash-wm end to end with the test panel on an in-process privileged connection (maps and reserves 800x48, ABGR8888 pixels in sash-wm equal a CPU draw; idle 500 ms: compositor frames 2 -> 2, 1 commit, 1 frame request; four moves of a 32x32 square: the damage sash-wm receives is exactly the two rectangles, the CPU draws 3072 of 38400 pixels per move after the second buffer's first full draw, 2 buffers; damage while a frame is held back waits and merges into one commit; a normal client cannot open a panel); GPU (ignored without one): the rounded scene with an ABGR8888 window renders exactly like ARGB8888 at scales 1, 1.5, 2 next to a dmabuf window (0 pixels differ); the panel on the GPU equals its buffer (0 of 38400 differ). A mutation (no buffer age) fails the move test.
    - Upload cost (`gpu_shm_upload_cost`, release, headless NVIDIA, 5120x1440 output, 119 frames, two runs): see the table below.
    - Crate boundaries: tools/check-deps.sh (run by check-release.sh and check-all.sh) fails if sash-wm's normal or build tree holds sash-ui or one of its 9 client-only crates (sash-ui, smithay-client-toolkit 0.21.1, calloop-wayland-source 0.4.1, wayland-protocols-experimental, tiny-skia, tiny-skia-path, strict-num, arrayref, arrayvec), if sash-ui's tree gets an unclassified crate, or if sash-ui depends on sash-wm; a mutation (tiny-skia added to sash-wm) fails it. The release check also looks for `sash_ui::`, a sash-ui error string and the test panel's marker. Features: `cargo tree -p sash-wm -e features,normal,build` is identical before and after the dev-dependency (672 lines), and two fresh release builds with and without it compile the same 144 crates at the same versions with identical features in all 177 rustc invocations (the binaries differ by 16 bytes: their build directory names).

| E1 upload, 5120x1440 output | client draw p50 / p99 | sash-wm import + finish p50 / p95 / p99 | import + render + finish p50 / p99 |
|---|---|---|---|
| panel 5120x64, full damage | 28-31 / 47-48 us | 224-229 / 294-320 / 593-742 us | 374-385 / 807-887 us |
| panel 5120x64, 64x64 damage | 3-4 / 55-62 us | 42-44 / 107-110 / 110-114 us | 183-199 / 254-283 us |
| full screen 5120x1440, full damage | 1863-1895 / 2225-2244 us | 3712-3778 / 5236-5272 / 5316-5423 us | 3958-4008 / 5622-5707 us |
| full screen 5120x1440, 64x64 damage | 4 / 61-75 us | 42-43 / 105-114 / 119-188 us | 226-239 / 381-556 us |

  - Notes: the first frame of each case is apart (textures created; the full-screen client's first draw is 13 ms, first touches of fresh shm memory). A full-screen upload every frame does not fit the 4.17 ms budget at 240 Hz (p95 5.3 ms), a 64x64 change costs about 43 us whatever the surface size: damage-limited upload is what keeps full-screen sash-ui surfaces (the launcher overlay) within budget. The client draws here are plain fills; real content costs more (M16: a dock with icons 917 us at 5120x64).
- **E1 accepted by the owner (tag m17a).** Decisions (rules in CLAUDE.md, "Shell and sash-ui (M17, owner, after M16)", and "Milestone routine"):
  - The fresh-clone step is tools/fresh-clone.sh: it clones the pushed main into a new directory and runs tools/check-all.sh there, so its counts come from the same runner output.
  - The launcher (E7) is a partial-damage client: one full-screen upload when it opens (3.7 ms p50, 5.3 ms p95 at 5120x1440), never per frame. The owner is asked before E7.
  - The terminal while the shell is dead: proposal A approved (compiled-in absolute, root-owned paths, unprivileged, the clean environment, always available, a notice that sash-shell is not running, every use logged). The chord comes with E6, in a "recovery" table in docs/keybinds.md, with a test. The restart backoff and cap come with E6.
  - Found while writing the E2 rules: tools/vm/build-iso.sh builds the shipped binary with `cargo build --release` for the whole workspace, so Cargo unifies features across sash-wm and sash-ui (for example xkeysym gains `bytemuck`, wayland-protocols-misc gains `client`). The crate-boundary check covers `-p sash-wm` only. Fix in E2: build-iso.sh builds `-p sash-wm`, the configuration the checks cover.
  - **Proposal (owner decides before E7): click outside the launcher closes it, without a full-screen buffer.** The launcher's surface is sized to the menu; what closes it on a click elsewhere:
    - A. **A request in the native Sash protocol (E5):** sash-shell marks its launcher layer surface "dismiss on outside press". While it is mapped, sash-wm treats a button press outside it like a popup grab's outside click: the press is not delivered, sash-shell gets a `dismissed` event and unmaps. For: works on any layer (overlay, so above fullscreen windows), whether the launcher was opened by a keybind or a click; exclusive keyboard focus as decided; the same semantics as M7 popup grabs (tested code to follow). Against: one more request and event in the native protocol (versioned XML, fuzzed, privileged), and compositor code that knows about it.
    - B. **An xdg_popup grabbed from the dock's surface:** the launcher is a popup of the dock (layer popups exist since M13b), so the M7 grab already dismisses it on an outside click and does not deliver that click. For: no new protocol, already built and tested. Against: a grab needs the serial of a recent press or key, so opening by a compositor keybind needs the serial handed over somehow; a popup of a top-layer surface draws below a fullscreen window; the position is tied to the dock.
    - C. **A full-output transparent surface with a 1x1 buffer scaled up (wp_viewporter) and the menu as a subsurface:** for: plain layer-shell, the click outside lands on our own surface. Against: needs viewporter (not built; roadmap with fractional scale), a transparent full-output surface in every hit test and blend.
    - D. **Close on keyboard focus loss (on_demand interactivity):** clicking a window takes the keyboard from an on_demand layer surface (M13b), sash-shell sees the leave and closes. For: nothing new. Against: the click is delivered to the window under it; a click on the empty background moves no focus and closes nothing; a keybind-opened launcher has no keyboard focus until clicked (on_demand), which breaks keyboard-only use.
    - Recommendation: A, built with E5's protocol and used in E7.
- **M17 E2: widgets, focus, accessibility, contrast** (rules in CLAUDE.md, "E2 rules (owner, after E1)"). Plan:
  - **Widget tree:** plain data in sash-ui with stable ids: containers (row, column, stack) and the widgets label, icon and button (label, icon, or both). Every node has its semantics: a role (group, label, image, button), an accessible name, states (focused, disabled, pressed) and its actions (activate). Accessible names are first-party strings or sash-text's client text; neither prints its content through Debug, and sash-ui logs nothing. An interactive widget without a name is an error the tree reports; every test tree is checked, and a test proves a nameless button fails the check.
  - **Layout:** integer logical pixels; row and column with fixed, content and flex sizes, padding, spacing and cross-axis alignment; stack. Flex space is shared with the floor to each and the remainder one pixel at a time from the first, so children cover the space exactly. Drawing maps logical edges to device pixels by rounding each edge, so neighbours stay adjacent at scales 1, 1.5 and 2 (goldens through the API; the panel itself stays at buffer scale 1 until fractional scale exists).
  - **Drawing:** each damaged region is drawn into a scratch pixmap of the region's size and copied into the buffer, so anti-aliased shapes (rounded fills, the focus ring) are clipped exactly. Labels and icons are cached per scale and redrawn only when their text or size changes.
  - **Icon widget:** draws an icon source (a symbolic mask recoloured with a theme token, or a full-colour image) at the device size. In E2 the only sources are test shapes built from tiny-skia paths; loading SVG and PNG files (resvg, the icon theme, Lucide or Tabler) is E3.
  - **Focus and keyboard (M16 B3):** Tab and Shift+Tab move between tab stops in tree order (which is the reading order; a test checks it against the geometry); a row or column marked as a group is one tab stop with roving focus, arrows inside it (no wrap), Home and End; Enter and Space activate a button; Escape is reported to the app (there are no overlays yet). Focus is never lost: a focused widget that is removed or disabled passes focus to the next, else the previous. A pointer press focuses without showing the ring; keyboard focus shows it.
  - **Focus ring:** 2 px, outside the widget with a 1 px gap, in the accent, at least 3:1 against the surface. It adds a shape (an outline) and never only changes a colour; hover changes the fill and adds an outline, pressed insets the fill.
  - **Contrast:** tokens for dark and light; a test computes every pair the widgets use (text at 92%, 55% and 35% over each surface, glyphs, the ring, text on a filled accent) and fails under its threshold (4.5:1 text, 3:1 non-text glyphs and the ring); 35% is allowed only on disabled and decorative items, which WCAG exempts, and a test checks that no enabled widget draws at 35%. Derived tokens: a darker accent fill for text, computed as the lightest step of the accent (same hue and saturation in HSL, darker) that gives white text 4.5:1; light-mode secondary text at the smallest alpha that passes on all three light surfaces (at most 5 points above 55%).
  - **Animation:** a tween of drawn rectangles and opacities over 180 ms, driven by a clock the tests set; logical state (focus, hover, pressed, activation) changes at once and input acts on it; a change during an animation starts from the drawn value toward the new target. Frames are requested only while a tween runs; afterwards idle is 0 frames again.
  - **Input in the panel:** pointer (enter, motion, button) and keyboard through smithay-client-toolkit, with its `xkbcommon` feature turned on: it adds no crate (xkbcommon 0.8.0, xkeysym, bytemuck and pkg-config are already in sash-wm's tree; tools/check-deps.sh passes) and only features in sash-ui's own build. Keys arrive as sash-ui's own key type. The test panel asks for on_demand keyboard interactivity.
  - **Tests:** layout unit and property tests (exact coverage, no overlap, inside the parent); hit-testing; Tab and arrow order; focus never lost; contrast; animation with fake time (state before any frame, interruption, the end of frames); goldens at 1, 1.5 and 2; end to end in sash-wm's harness (a click activates, Tab moves the ring, damage covers only the changed widgets, idle 0 frames after an animation ends).
  - **E2 done, accepted by the owner (tag m17b).** Built as planned: sash-ui modules `tree` (nodes, `Text`, semantics, `issues`), `layout`, `focus`, `anim`, `theme`, `icon`, `input`, `ui` (the host, a `View`); the canvas gained a scale, anti-aliased rounded fills and rings (drawn in a scratch pixmap of their bounds inside the clip), masks and images; the panel gained pointer and keyboard input (SCTK's `xkbcommon` feature, no new crate), `Keyboard` interactivity in `PanelSpec`, and frames while the view animates.
    - Derived tokens: accent fill under text, dark **#006CDA** (white 92% on it 4.51:1; the accent #0A84FF gives 3.31), light **#006ADE** (4.56:1; #007AFF gives 3.64); light secondary text **56%** (was 55%: 4.63 / 4.95 / 4.63 on #F2F2F7 / #FFFFFF / #E5E5EA, 55% gave 4.49 on #E5E5EA). Every pair is printed by `theme::tests::every_token_pair_meets_its_threshold`. Note: the dark accent fill against the dark surfaces is 3.37 / 2.76 / 2.25 (the fill's edge is not a required boundary; the text on it identifies the control).
    - Found and fixed: `Panel::connect` returned before sash-wm had processed the panel's get_pointer and get_keyboard (sent from the seat-capability handler during the first roundtrip, not yet flushed), so a pointer already moving could enter before the pointer object existed and the panel saw no enter until the pointer left; a second roundtrip in `connect` fixes it (the end-to-end click test clicks right after the first commit). A zero-height child lost its width when clipped to its parent (found by the layout property test); clipping is per axis now.
    - Tests: sash-ui 24 widget tests (names enforced, semantics, Tab order and wrap, arrows and Home/End, group memory, focus never lost, keyboard reaches and activates every control, click and release rules, fake-time animation with interruption, frames stop after 180 ms, damage only of the changed widget, client text never printed, the ring adds pixels only outside the widget at 1, 1.5, 2, enabled text never at 35%, a redraw of any damage equals a full draw, layout and scale property tests, goldens dark at 1, 1.5, 2 and light at 1) and 4 theme tests; sash-wm 3 end-to-end tests (a click activates and gives the on-demand panel the keyboard, Tab/Right/Enter, sash-wm holds the CPU's draw; every commit of a ring animation damages only the ring's path, then 500 ms idle: 0 commits, 0 compositor frames; hover damages only the hovered button). The headless harness returns frame callbacks unpaced: the 180 ms ring animation drew about 80 commits there; on real outputs frames are paced by the compositor.
    - Features: `cargo tree -p sash-wm -e features,normal,build` and its crate list are identical to E1 (672 and 180 lines).
- **E2 accepted by the owner (tag m17b).** Decisions (rules in CLAUDE.md, "After E2"): interactive shapes get an outline or a state shape, never only a fill; the derived accent fills #006CDA and #006ADE are a floor (a test fails if they are lightened). **Tab order is the document order of the widget tree** (parents before children, children in the order they were added), not screen position: a tree whose order differs from what is on screen tabs in tree order; the builder of a screen orders its tree to read naturally.
- **M17 E3: icon lookup and SVG** (rules in CLAUDE.md, "E3 rules (owner, after E2)"). Research first:
  - **Icon set: Tabler (MIT), chosen.** Compared @tabler/icons 3.50.0 (2026-10-27, 5203 outline icons, npm sha1 fb2bdeec8896e173c34789902aeb51ffda139753) and lucide-static 1.70.0 (2026-11-06, 2322 icons, sha1 5e8408d50248890e4262e79b8f7477056bbc2400), downloaded into the scratchpad only. Both: every icon a 24 x 24 viewBox, stroke-width 2, round caps and joins, `currentColor`. Both cover every needed glyph. Tabler is chosen because: one licence and one copyright holder (MIT, Paweł Kuna), where Lucide is ISC plus Feather's MIT notice for many of the glyphs needed here (power, search, clock, moon, x, maximize); a dedicated window-maximize glyph; releases about every few weeks (Lucide released daily that week). Glyphs: power `power`, restart `refresh`, suspend `moon`, search `search`, folder `folder`, apps `layout-grid`, close `x`, maximize `window-maximize`, restore `copy` (two overlapping squares, as the bar's M11b glyph), fullscreen `arrows-maximize`, settings `settings`, clock `clock`, network `wifi`, `wifi-off`, `network`, volume `volume`, `volume-2`, `volume-3` (muted), notification `bell`. Only these SVG files are vendored (sash-ui/icons/tabler/, with the upstream LICENSE), never the whole set. Tabler files start with an invisible `<path stroke="none" d="M0 0h24v24H0z" fill="none"/>` (a bounding box); harmless.
  - **resvg:** 0.49.0 (2026-10-24), Apache-2.0 OR MIT, MSRV 1.85; with default features off (no text, no system fonts, no memory-mapped fonts, no svgz, no raster images inside SVG). It needs **tiny-skia 0.12.0** (2026-02-02, BSD-3-Clause; sash-ui is on 0.11.4): sash-ui moved to 0.12.0 in a trial and every sash-ui test and golden passed unchanged. New crates in Cargo.lock (all licences pass cargo deny): resvg 0.49.0, usvg 0.49.0, roxmltree 0.21.2, svgtypes 0.16.2, simplecss 0.2.2, kurbo 0.13.1, polycool 0.4.0, euclid 0.22.14 (in the lock, not built), float-cmp 0.9.0, data-url 0.3.2, imagesize 0.15.0, rgb 0.8.53, siphasher 1.0.4, pico-args 0.5.0 (a command-line parser resvg and usvg list as a normal dependency), and tiny-skia / tiny-skia-path 0.12.0 replacing 0.11.4. Alternative: resvg 0.45.1 (2025-04-17) keeps tiny-skia 0.11 but adds a second png (0.17), bitflags 1, base64 and xmlwriter.
  - **Debian packages for Depends:** adwaita-icon-theme 48.1-1 (trixie; "CC-BY-SA-3.0 or LGPL-3, and CC-BY-SA-4.0" in debian/copyright; already a Depends for the cursors, M11a), hicolor-icon-theme 0.18-2 (trixie; GPL-2+, the directory skeleton apps install into). Both are data read at run time, not linked.
  - **Owner answers (E3):** resvg 0.49.0 with its crates approved, tiny-skia 0.12.0; icon lookup in /usr/share/icons and /usr/share/pixmaps only (per-user and Flatpak icons get the fallback: known limit); png 0.18 a normal sash-ui dependency, no XPM; the time budget is bounded work (caps) plus a timed parse and draw, an icon over budget is the fallback and remembered for the session.
  - **E3 done, waiting for the owner (tag m17c).** sash-ui's `icon` module: `name` (IconName: a name, never a path; IconPath: the absolute-path case, checked on its own), `index` (index.theme), `lookup` (the spec's FindIcon: theme, parents depth first, hicolor, pixmaps; exact size first, else the smallest distance; depth 8, loops refused; listings read once, capped), `svg` (resvg behind sash-ui's own checks), `png`, `cache` (8 MiB, LRU, never evicts an icon a widget holds), `symbols` (the 20 Tabler glyphs, embedded), `loader` (symbols, names and paths; every failure is the fallback icon, `app-window`, and is remembered for the session). `IconSource::raster` now takes the scale and returns a shared raster; `SymbolIcon` and `ThemedIcon` are the widget's sources. Accent buttons now have a 1 px accent outline (2 px on hover), 3:1 or more on every surface.
    - Constants: SVG 256 KiB, 20 000 XML nodes, 64 levels, 16 `use`s (no `use` of something holding a `use`, at most 20 000 nodes copied), a canvas side of at most 16 384; PNG 1 MiB and 1024 px a side; index.theme 256 KiB, 512 directories, 16 parents; icon names 255 bytes; 20 000 names per listing; rasters at most 512 px; the time budget 50 ms for parsing and again for drawing.
    - Found by the fuzz-style tests: tiny-skia 0.12 fails on extreme geometry (a circle of radius 1e30): in debug builds a `debug_assert!`, in release builds an out-of-range slice index in its pipeline (a panic, no memory unsafety); the first long run hit it in 4802 of 200 000 SVG-ish cases, each caught. Fix: drawn geometry beyond 65 536 units of the origin (`MAX_GEOMETRY`, checked on usvg's stroke bounding box) is refused before drawing; usvg's conversion and resvg's drawing also run under `catch_unwind` as a backstop (release unwinds, owner after M14). The long run after the fix: 0 panics.
    - Long fuzz-style run (`long_fuzz`, release, stable): 200 000 random-byte cases (index.theme, SVG, PNG, icon names, icon paths) and 200 000 SVG-ish cases (random tags, uses, filters, huge numbers, DTD fragments) in 62 s, 0 panics. The normal suite runs 2 000 of each.
    - Logs: sash-ui logs nothing, and names and paths print as `IconName(..)` / `IconPath(..)`. usvg and resvg use the `log` crate (26 messages with arguments, some carrying ids from the file); nothing reaches a log unless the process installs a `log` backend. Rule for sash-shell (E6): no `log` backend, or one that drops the `usvg` and `resvg` targets.
    - Survey of the host's own SVGs under the limits (`survey_system_svgs`, release, 48 px; host themes, not trixie's): Adwaita 712 of 717 drawn, 5 refused (each embeds a raster `<image>`: audio-headphones, audio-headset, scanner, application-x-addon, the legacy preferences-desktop-appearance-symbolic); hicolor 40 of 45 drawn, 5 over the 256 KiB cap (one vendor's app icons, 329 to 455 KB); breeze (not read by Sash) 19 368 of 19 879 drawn, mostly refused for a DTD. Slowest file 5.6 ms, under the 50 ms budget. A refused file gives the fallback even when the theme has the same icon in another format or size (the spec picks one file; trying the next is not built).
    - Known limits: per-user and Flatpak icons get the fallback (owner, E3); XPM is not supported; SVGs with a DTD, `pattern`, `image` or fonts are refused (the fallback), which can hit some full-colour app icons; text inside SVG icons is not drawn.
- **Later (owner, after M14 step 1):** cargo-fuzz for sash-text's public API: a separate fuzz/ directory outside the workspace, nightly only, never part of a normal or release build; done before the v1 gates.
- **Roadmap (owner, after M14 step 1):** the full bidi algorithm (paragraph direction, bracket mirroring; right-to-left runs are already reordered per run, the Arabic result is unverified by a reader) in sash-text before the first apps that show user content (Text Editor, Files).

Open questions (owner, after M12; no building): privileged paths for portals, IME and on-screen keyboards. The trust rule says a privileged connection is one sash-wm created; each option says who gets one.
- **Screen sharing (xdg-desktop-portal).** Apps ask the portal over D-Bus; a portal backend captures and streams through PipeWire.
  - A. sash-wm starts a first-party portal backend with a privileged socket; the backend shows a compositor-drawn picker and indicator. For: one trusted capturer, consent on screen. Against: a portal backend and PipeWire integration to build; D-Bus exposure.
  - B. sash-wm streams to PipeWire itself (no capture protocol at all). For: no Wayland capture protocol exists for anyone. Against: PipeWire inside the compositor (size, crashes take the session down).
  - C. No screen sharing. For: nothing to attack. Against: video calls cannot share screens.
- **Input methods (IME, zwp_input_method_v2).** An IME sees every key typed into text fields.
  - A. sash-wm starts one fixed IME (for example fcitx5 or ibus from a fixed path) with a privileged socket. For: works with existing IMEs. Against: third-party code with every keystroke; the fixed choice is a setting in disguise unless one IME is chosen.
  - B. A first-party IME in sash-ui later. For: trusted code. Against: a large project per language.
  - C. None (today). Against: CJK users cannot type.
- **On-screen keyboard (zwp_virtual_keyboard_v1).**
  - A. A first-party on-screen keyboard started by sash-wm, privileged. For: small, trusted. Against: to build.
  - B. sash-wm draws the keyboard itself (no protocol). For: no injection protocol at all. Against: UI code inside the compositor.

Proposals (owner, after M11b; no work until approved):
- **Hiding windows (minimize) through the dock.** A window can be hidden and brought back from the dock once a dock exists (a layer-shell client). Not a third layout mode: a hidden window keeps its tiled or floating state and its leaf (as a placeholder while hidden). No minimize button in the bar until decided.
- **Cursor size as an accessibility setting.** The cursor size is the constant 24 today; it could join the closed settings list (with the input group or a new accessibility entry) after comparing 24 and 32 on the owner's hardware.

Roadmap after M9 (no work now), in order:
1. **Clipboard and drag-and-drop.** M10 (above).
2. **xdg-decoration.** Lets clients drop their own title bars in the tiled layout; sash-wm draws none (no borders yet).
3. **layer-shell.** For the shell (panel, launcher, notifications), which is a sash-ui client.
4. **fractional-scale and viewporter.** HiDPI monitors; together, since fractional scaling relies on viewporter.
5. **XWayland.** Last: the largest piece, and only for legacy X11 apps. Splash windows (forced floating) come with it.

Later (owner, after M9 stage B): **variable refresh rate (VRR)**, off in M9.

Before daily use (owner, after M9 stage B): **Xcursor theme loading.** On DRM, sash-wm draws only its built-in arrow for every named cursor shape; client-chosen shapes (text beam, resize arrows, hand) need an Xcursor theme loaded from the system's icon theme directories.

### Window manager requirements, after the design phase (owner, 2026-11-07; recorded only, not implemented)

Recorded as given by the owner. Nothing here is built yet. The rules are in CLAUDE.md ("Window manager requirements (owner, after the design phase)", owner-approved), and each older rule listed at the end is marked superseded there.

**Decisions**

1. **Gaps and edges.**
   - Outer gap 13 px and inner gap 8 px, everywhere: tiling, snap zones and maximize. Fullscreen has no gaps.
   - The corner rule and the screen-edge border rule are removed: every corner is rounded and every edge has the hairline border.
   - Dock zone 13 + 97 = 110 px for a dock at the bottom, left or right; windows start 123 from the screen edge (110 dock zone + 13 outer gap), 13 px from the dock.
   - Unfocused windows are dimmed: 14% in the dark theme, 4% in the light theme.
2. **New settings for the closed list:** dock position (bottom, left, right; per monitor); focus follows cursor (default on).
3. **Focus follows the cursor, sloppy.**
   - The pointer over a gap, the wallpaper or the dock keeps the current focus.
   - Focus changes only on real pointer motion: window geometry changing under a stationary pointer never changes focus; there is no pointer warp; a keyboard focus move stays until the pointer enters a different window.
   - Popups, the launcher, the lock screen and move/resize grabs keep focus.
   - The same rule applies across monitors.
4. **Where new tiled windows open: at the pointer, on the monitor under the pointer.**
   - The diagonals of the tile under the pointer choose the side (top, bottom, left, right); a centre zone (23.6% each way) splits the longer side. The split is 50:50.
   - Minimum tile 233 x 144 px; if a split would go below it, the other axis is tried, else the window floats.
   - Floating windows are not targets (the tile beneath is used). The pointer in a gap uses the nearest tile. The pointer over the dock or outside the usable area uses the focused tile. A pointer that never moved uses the focused tile.
   - The same rule applies to drag and drop.
   - Dialogs, windows with a parent and fixed-size windows keep the existing float rules (centred on the parent) and are never placed by this rule.
5. **Only windows the user started are placed at the pointer and take focus:** started from the dock, the launcher or a keybind, through an xdg-activation token from sash-shell. Tokens are single use and expire after 34 s (proposal). Other windows open unfocused in the default spot and show needs-attention in the dock.
6. **Snapped windows in floating mode form a group:** a tree of zones, using the same rectangle code as tiling, so the gaps are identical by construction.
   - Dragging a shared edge moves the neighbours with the same gaps. Adjacency comes from the zone tree, not from windows that happen to touch. Keyboard resize follows the same rule.
   - Resizing an outer edge, or moving the window, unsnaps it; a window that is unsnapped is no longer affected. The space it vacated stays empty and the neighbours stay as they are.
   - Minimum sizes and client minimum sizes stop the edge.
   - Floating windows that overlap the group are not part of it.
   - Groups are per workspace and monitor.
   - Snap zones must be tree-compatible (halves, thirds, quarters), not freeform.

**Milestones from the design spec (owner, after the design phase; docs/design.md)**

- **Blur, shadows and grain in the compositor**, a milestone of its own, before the glass dock in E6; otherwise the dock ships opaque first (the opaque chrome colour, as reduce transparency). Blur budget: the dock plus the launcher at 5120x1440 under 0.5 ms p99, and the blur is drawn again only when what is behind it changes. The shell asks the compositor for blur behind its surface: how is investigated first (there is no settled protocol; options and a recommendation before any code).
- **Into E5** (with the window list, the native protocol and xdg-activation): minimize, needs-attention, and the flags the placement and focus rules need (user-started by token, placement at the pointer, focus on map).

**Open questions (not decided)**

- a. GUI apps started from a terminal have no token. Proposal: a new window whose process descends from the focused window's process counts as user-started.
- b. Minimize in tiling. Proposal: the tile is released to its neighbour; restoring reinserts the window by the placement rule (the pointer), with the last slot remembered as a fallback; the same for snapped groups.
- c. Raise on focus in floating mode. Proposal: no (raise on click).

**Rules in CLAUDE.md these change** (each marked superseded there):
- "Gaps (M15b, owner)": inner gaps only, no outer gap; a maximized window fills the usable area; the corner rule ("a window corner is rounded unless both of its edges lie on the usable area's boundary"). Decision 1 replaces these.
- "Decorations (M11b, owner)", "Output edges": no border and no resize zone on edges on the output boundary. Decision 1 removes the border part; whether the resize zones on those edges come back is not stated.
- "Settings and configuration": the closed list gains dock position and focus follows cursor (decision 2).
- "Floating (M4)": click-to-focus for all windows. Decision 3 makes focus follow the cursor (with the setting on); open question c is about raising.
- "BSP tiling (M3)", rule A: a new window splits the tile under the pointer along the longer side as the second child. Decision 4 replaces the side choice (diagonals and a centre zone), adds the 233 x 144 minimum and the gap and dock cases; the "never moved counts as no pointer" rule stays.
- "Focus on open (owner, M9e)": every new window takes focus when it maps. Decision 5 limits that to user-started windows.
- "Snapping and fullscreen (M5)": snapped windows are independent; the seven default zones; maximize is a whole usable-area rectangle. Decision 6 adds groups and thirds.
- "Layer-shell": the first-party panel rule (exclusive zone = visible size plus margin) gives the dock's 110 px zone; decision 1's 123 px adds the outer gap.
- Not existing yet, assumed by these decisions: workspaces, more than one monitor (hotplug of other monitors is out of scope today), minimize, needs-attention in the dock, xdg-activation (E5), the dock itself (E6).

### M18a: gaps and geometry (owner; rules in CLAUDE.md, "Gaps and geometry (M18a, owner)")

- Outer 13 / inner 8 logical px everywhere (tiling, snap zones, maximize), none for fullscreen; the outer gap on top of the usable area; every tile and snapped window fully rounded with a hairline on all edges; radius 13; one function for every visible rectangle; per-edge rounding to physical pixels; debug overrides SASH_DEBUG_OUTER_GAP_PX, SASH_DEBUG_INNER_GAP_PX, SASH_DEBUG_RADIUS_PX (SASH_DEBUG_GAP_PX removed). Colours unchanged (M18c). Resize zones unchanged.
- Found while planning: Smithay 0.7's `Rectangle::to_physical_precise_round` rounds the position and the size separately, not each edge, so at scale 1.5 a rectangle's right edge can land a pixel off the per-edge result; sash-wm gets its own per-edge conversion for visible rectangles, clips and decoration areas.
- Values in code today that docs/design.md does not have (CLAUDE.md, "Design values"; listed for the owner, not changed in M18a): the M16 palette (#1C1C1E, #2C2C2E, #3A3A3C, ..., text 55%, accent #0A84FF) against the spec's palette (M18c); the bar 32 px against the spec's 34 (buttons close, maximize, minimize; title centred, M15 has it left-aligned); the border colours #0A84FF / #3A3A3C (the spec: never a coloured outline); sash-ui's focus ring 2 px with a 1 px gap (the spec: 3 px off), button height 32, padding 12, icon gap 8 (in the scale), radius 0.25 x the shorter side (the spec: 0.236, at most 21); the Tabler chrome icons (approved in E3, tag m17c) against the spec's "Chrome glyphs: Lucide (ISC) 1.75 px"; the snap preview fill #0A84FF at 30% and 80%; the cursor size 24 (the spec leaves 21 or 34 open).

- **M18a done, waiting for the owner (no tag).** `layout/gaps.rs` holds the one visible-rectangle function (`visible(cell, usable, gaps)`: the outer gap on edges on the usable area's boundary, floor and rest of the inner gap inside, never below 1 px) and the per-edge physical conversion (`to_physical`, `physical_edge`). `MonitorLayout::inset` calls it for tiles, maximized tiles (the usable area as the cell), snapped windows, the top zone, the snap preview (`zone_visible_rect`), configure sizes and drop targets (`gap_owner` by cell); nothing else computes a gap. Shapes round every corner; decorations have the border on every edge; resize zones go by the cell, so they are unchanged. `Shape::new`, the tile clip, the snap preview, the backdrop and decoration fills use per-edge physical rectangles (`render::Solid` replaces Smithay's `SolidColorBuffer`, which rounds the size apart from the position). A drop on a window's own border (now also on screen edges) goes to that window, like a drop in a gap.
    - Found by the long property run: `f64::round` rounds halves away from zero, so at scale 1.5 two neighbours on an output left of the origin were 13 px apart instead of 12; every per-edge conversion now rounds halves up (`floor(v * scale + 0.5)`), the same on both sides of zero.
    - At scale 1.5 the outer gap is 13 x 1.5 = 19.5 px, so it is 19 or 20 whole pixels depending on where the usable area's edge falls; the inner gap is exactly 12 (the 4 px halves are 6 px). At 2 both are exact (26 and 16).
    - Tests: `layout/gap_cases.rs` (1 to 4 columns; a column split top and bottom; a panel on each edge, 13 px from the window, the 110 px dock zone giving 123; maximize = usable area minus 13; fullscreen without gaps; every zone and its preview; quarters by drag and by chord; every gapped rectangle equals `gaps::visible` of its cell); the invariant check verifies the outer and inner insets of every window and the 8 px between neighbours; `physical_gaps_at_scales_1_1_5_and_2` (500 cases in the suite) and `long_physical_gaps` (200 000 cases, 25 s, release, 0 failures): no overlaps, exactly 8 x scale between neighbours, the outer gap within floor..ceil of 13 x scale; end to end: tiles 381 x 572 at 800 x 600, maximize 772 x 572, the gap and the cut-off corner fall through, the corner zone works inside the 13 px arc; CPU goldens `tiles-x1/1.5/2` and `window-x*` (radius 13) in src/tests/fixtures/rounded; GPU captures docs/screenshots/m18a-gaps-x1.png, -x1.5, -x2. Mutation: rounding the position and size apart (Smithay's way) fails `physical_edges_round_on_their_own` and the physical property test.
    - Existing tests changed by the removed screen-edge border rule (every client is now 2 px smaller per axis at gap 0, and the client's first pixel is 1 px in): the harness's `tile()` helper and about 30 expected sizes; the output-edge decoration tests now check that every edge has its border, that no zone appears there and that the pixel inside the border is the client's.

| Constant | Old | New | File |
|---|---|---|---|
| Outer gap | none (0) | 13 px (`OUTER_GAP`) | sash-wm/src/layout/gaps.rs |
| Inner gap | `GAP` 8 px in layout/monitor.rs | `INNER_GAP` 8 px | sash-wm/src/layout/gaps.rs |
| Window radius | 10 px | 13 px (`RADIUS`) | sash-wm/src/layout/shape.rs |
| Maximize inset | 0 (the whole usable area) | 13 px on every side | (through `gaps::visible`) |
| Border on screen edges | none | 1 px (as every edge) | sash-wm/src/layout/monitor.rs |
| Debug override, gap | SASH_DEBUG_GAP_PX | removed | sash-wm/src/windows.rs |
| Debug overrides, gaps | none | SASH_DEBUG_OUTER_GAP_PX, SASH_DEBUG_INNER_GAP_PX (0 to 64) | sash-wm/src/windows.rs |
| Debug override, radius | SASH_DEBUG_RADIUS_PX, default 10 | the same, default 13 | sash-wm/src/windows.rs |

    - Render time (`gpu_rounded_cost_by_resolution`, release, headless NVIDIA, 300 frames per run, each frame whole and waited for; the old code measured in a worktree of 0df3b29 with the same two resolutions, runs alternated before, after, before, after; budget 4.17 ms):

| Output | Scene | Before p50 / p95 / p99 | After p50 / p95 / p99 |
|---|---|---|---|
| 5120x1440 | 10 floating windows with bars, square | 764-813 / 2183-2214 / 2248-2369 us | 766-802 / 2186-2224 / 2260-2326 us |
| 5120x1440 | the same, rounded (10 before, 13 after) | 700-719 / 1941-1977 / 2078-2203 us | 698-720 / 1917-1971 / 2091-2197 us |
| 3440x1440 | 10 floating windows with bars, square | 737-743 / 2153-2174 / 2268-2327 us | 735-742 / 2168-2180 / 2254-2349 us |
| 3440x1440 | the same, rounded | 633-634 / 1898-1913 / 2037-2111 us | 624-633 / 1886-1936 / 2041-2072 us |
| 5120x1440 | 10 tiles with the gaps, rounded | (new scene) | 319-327 / 378-451 / 1632-1675 us |
| 3440x1440 | 10 tiles with the gaps, rounded | (new scene) | 266-282 / 342-370 / 1635-1724 us |

    - VM scenario: two checks moved with the gaps (a window floated from its tile now starts 13 px in): 17g (the title in the bar) and 17f (a bar drag, then the close button) are offset by the outer gap. 17f also exposed an old scenario bug: it used step 1's output mode (1920x1200) after the unplug test had left the guest at 1280x800, so every absolute y landed at two thirds of its value (the old press at y 16 reached y 11, still inside the old bar, by luck; at 29 it reached 19, the top resize zone). 17f now reads its session's own mode, as 17g does. 38 of 38.
    - No regression: before and after are within the spread between runs. Floating windows have no gaps, so the floating scene measures the radius and the border change; the tiled scene is the gapped case (cheaper: tiles do not overlap).
- **After M18a (owner, the M18b pre-step): each gap is rounded to whole physical pixels once per scale.** The 19-or-20 outer gap at 1.5 is gone: `gaps::physical_gap` rounds a gap once (halves up: 13 at 1.25 is 16, at 1.5 is 20, at 1.75 is 23, at 2 is 26; 8 is 10, 12, 14, 16), and `gaps::visible_physical` places the edges: the cell's edges rounded each on its own (as before), then inset by the rounded outer gap on boundary edges and by the floor half and the rest of the rounded inner gap on interior edges (never below 1 px). So the outer gap is the same on all four sides and every inner gap is the same, at every scale and wherever the output is (left of and above the origin too).
    - `gaps::Frame` holds a window's logical and physical rectangles; `MonitorLayout::frame` gives it (gapped windows through `visible_physical`, others per edge) and `zone_gapped` gives the snap preview's cell (its frame depends on the scale it is drawn at). The shape, the tile clip, the client surface's position, the decoration fills, the glyphs, the ring and the bar fill are all placed by the frame (`Frame::map`: an edge is measured from the nearer window edge and that distance rounded, so a 1 px border is the same width on both sides). The shader fills and the ring get the frame's exact pixel rectangle as a clip (a `clip` uniform); Smithay draws their element one logical pixel larger, since its own rounding may fall a pixel short of the frame's edges.
    - Tests: `each_gap_is_rounded_once_per_scale` (the four outer gaps and both inner gaps of a 1 | 2 / 3 layout at 1, 1.25, 1.5, 1.75 and 2, on outputs at negative x and y, odd sizes); `a_frame_maps_its_own_edges_and_keeps_inner_widths`; the property test is now `physical_gaps_at_five_scales` (500 cases; exact outer and inner gaps at the five scales, no overlaps) and `long_physical_gaps` (200 000 cases, 25 s, release, 0 failures). The tiles golden at 1.5 was blessed again (now 20 px on every side and 12 between tiles, counted in the image). Mutation: rounding the gapped rectangle per edge again (`to_physical(visible(..))`) fails `each_gap_is_rounded_once_per_scale`, `physical_gaps_at_five_scales` and the tiles golden.

### M18b: theme tokens, window decorations, focus presentation (owner; rules in CLAUDE.md, "Theme, decorations and focus (M18b, owner)")

- Owner answers before the rules (M18b):
  - The one theme module is a new crate, `sash-theme`: the token table of docs/design.md (dark and light), the appearance choice and the contrast maths, no dependencies. sash-wm and sash-ui both depend on it; sash-text stays text-only.
  - The light hover square is the spec's overlay `#1B2126` at 12% (the brief said black 12%; the spec's token wins).
  - Bar glyphs and the title: the text token when focused, the secondary token when not (dark white 92% / 62%, light #1B2126 / #5A636A).
  - sash-ui maps to page, raised and chrome (both themes have them; the dark-only card is unused); hover is the overlay at 5%, pressed and selected 8%; no 35% level (a disabled control uses the secondary token plus a state shape).
- Decided while writing the rules (for the owner to confirm): the reserved minimize slot is part of the bar (a drag there moves the window, a press focuses and raises it; no glyph, no hover square, no action of its own); the automatic appearance has no source yet and means dark; the dim is a field in sash-wm's state, default on, with no environment variable; the bar fill reaches under the outline (the outline is drawn on top), so no background shows through a 1.5 px outline at fractional scales; the title is laid out as one isolated run (no full bidi; a known limit since M14).
- Out of scope: minimize (E5), shadows, blur and glass, the dock, M19.
- **M18b done, waiting for the owner (no tag).**
    - `sash-theme` (new crate, no dependencies): the docs/design.md tokens dark and light (`Theme::DARK`, `Theme::LIGHT`), `Appearance` (automatic means dark until it has a source), the accent presets (teal default, blue), the focus ring (2 px, 3 px off), `over`/`contrast`, and `pairs()` (every pair the spec uses). `every_token_is_the_spec_table` reads docs/design.md, cuts its two colour lists at ", " and compares them item by item with the tokens written the spec's way (`spec_items`); the blue preset line and the focus ring sentence are checked the same way.
    - sash-wm: `Sash::appearance` and `Sash::dim` (the effect toggle, default on); `decorations::pieces(theme, outer, decoration, look)`: bottom to top the dim (unfocused, not fullscreen, the client area only), the bar (reaching under the outline), a hovered button's square (21 px, radius 5, its own rounded shape in the shader), the glyphs (`glyphs.rs`: 15 px, 2 px stroke, Tabler proportions, anti-aliased 5 x 5 samples per pixel at the output scale), the title, then the outline (a ring at the outline token, never coloured). Glyphs and titles are drawn pixel for pixel (`render::Exact`). The title (`titles::title_box`) is centred on the bar in physical pixels within the title area (the bar less 3 x 34 + 8 px on both sides). The snap preview: the accent at 12% and a 1 px edge at 60%, through the window radius's rounded shape, by its frame. The clear colour is the theme's page; the fixed-size fullscreen backdrop and the built-in arrow use the spec's black and white; the debug outline palette is made of dark tokens.
    - sash-ui: `theme.rs` maps widgets to the tokens (page, raised, chrome; hover 5%, pressed 8%; secondary for disabled; the accent fill is the accent, text on it the spec's); the derived tokens, the 35% level and their tests are gone. A disabled accent button is an outline without fill. The focus ring is 2 px wide, 3 px off.
    - Found and fixed in sash-ui's canvas: a partial redraw whose clip cut through an anti-aliased rounded shape differed from a full draw by 1 to 2 levels (tiny-skia's coverage changes where a path meets the scratch pixmap's edge). The 3 px ring's damage was the first to reach a neighbour's corner. `fill_path` now rasterises the whole shape and blends in only the clipped part; `a_clip_through_a_rounded_shape_matches_a_full_draw` fails on the old code.
    - Found in the GPU captures: the outline tokens are translucent (white 8 / 14%, black 10 / 18%) and sash-wm's 1 px outline lies outside the client (the M11b geometry), so beside the client nothing of the window is under it and the background showed through (beside the bar, the bar is under it). The outline is now the token drawn over the bar tone, made opaque (`sash_theme::over`): in the bar the pixel is the same as before; beside the client it is a solid hairline. Tokens unchanged; for the owner to confirm.
    - The contrast test (sash-theme) found that the secondary token as a glyph on the hovered close square is 2.07:1 (dark) and 1.80:1 (light), under 3:1; a hovered button's glyph therefore uses the text token in both focus states (3.08:1 dark, 4.77:1 light; the M11b behaviour: hover brightened the glyph). For the owner to confirm; no token was changed.
    - Tests: the token table and presets; contrast of 54 spec pairs plus 24 widget pairs, none under its threshold; `tests/look.rs`: contact sheets (fixtures/decorations/windows-{dark,light}-x{1,1.5,2}.png: focused, unfocused, hovered close, hovered maximize, maximized with the restore glyph, a tile focused, unfocused with and without the dim), the bar tone, the dim on the client area only, the outline never coloured, titles (short, long, empty, RTL, long RTL, mixed script) never reaching the reserved slots and centred within 1 px when short at 5 scales and 4 widths; `the_reserved_slot_is_bar` (no hover square, no action, a click focuses, a drag moves); decor unit tests for the new geometry; the GPU test now compares every pixel of two whole windows (bar, glyphs, dim, outline, cut corners) with the CPU reference (tests/reference.rs) at 1, 1.5 and 2: worst difference 2, 1 and 2 levels over 147k, 328k and 579k pixels. Mutations: the dim drawn over the bar fails 4 tests (the goldens, the bar tone, the dim test, the title bars); swapped bar tones fail 6.
    - Captures (real GPU path): docs/screenshots/m18b-{dark,light}-x{1,1.5,2}.png.

| Constant or colour | Old | New | File |
|---|---|---|---|
| Bar height | 32 | 34 | sash-wm/src/layout/decor.rs |
| Button hit area | 32 x 32 | 34 x 34 | sash-wm/src/layout/decor.rs |
| Glyph | 12 px mask, about 2 px lines, no anti-aliasing | 15 px, 2 px stroke, anti-aliased (`GLYPH_STROKE`) | sash-wm/src/layout/decor.rs, sash-wm/src/glyphs.rs |
| Hover square | 24 px, square | 21 px, radius 5 (`HOVER_SQUARE`, `HOVER_RADIUS`) | sash-wm/src/layout/decor.rs |
| Title placement | after the buttons, 12 px padding (`TITLE_PADDING`), left-aligned | centred; 3 slots x 34 + 8 off both ends (`SLOTS`, `TITLE_MARGIN`) | sash-wm/src/layout/decor.rs |
| Title weight and ink | 500 / white 92% focused, 400 / white 55% not | 500 / text, 400 / secondary | sash-wm/src/titles.rs |
| Bar fill | #2C2C2E | #15191C focused, #1B2024 not (light #E5E9EC, #EEF1F3) | sash-theme/src/lib.rs |
| Border / outline | #0A84FF focused, #3A3A3C not | white 14% / 8% (light black 18% / 10%) over the bar tone, opaque | sash-theme/src/lib.rs, sash-wm/src/decorations.rs |
| Glyph ink | white 92% focused or hovered, 35% not | text focused, secondary not, text when hovered | sash-theme/src/lib.rs |
| Hover close | #FF453A | #FF453A (the token) | sash-theme/src/lib.rs |
| Hover maximize | #3A3A3C | overlay 12% (white; light #1B2126) | sash-theme/src/lib.rs |
| Inactive dim | none | black 14% (light 4%), client area of unfocused windows | sash-theme/src/lib.rs, sash-wm/src/decorations.rs |
| Snap preview | #0A84FF 30% fill, 2 px edge at 80%, square | accent 12% fill, 1 px edge at 60%, radius 13 | sash-wm/src/render.rs |
| Clear colour | #1A1A1A (0.1) | page (#1D2226; light #FFFFFF) | sash-wm/src/render.rs |
| Backdrop, built-in arrow | black, white literals | `sash_theme::BLACK`, `WHITE` (same values) | sash-wm/src/render.rs |
| Debug outline palette | 26/26/26, 52/56/64, 72/62/48, 190, #0A84FF, white, 255/64/64, 140 | page, raised, accent tile, secondary over page, accent, text over page, close hover, hairline (dark) | sash-wm/src/record/outline.rs |
| sash-ui surfaces | #1C1C1E, #2C2C2E, #3A3A3C (light #F2F2F7, #FFFFFF, #E5E5EA) | page #1D2226, raised #22282C, chrome #15191C (light #FFFFFF, #F3F5F7, #E5E9EC) | sash-ui/src/theme.rs |
| sash-ui text | white (light black) at 92 / 55 / 35%; light secondary 56% | text white 92%, secondary white 62% (light #1B2126, #5A636A); no 35% | sash-ui/src/theme.rs |
| sash-ui accent | #0A84FF / #007AFF | #5EC4BE / #0B6E6E | sash-theme/src/lib.rs |
| sash-ui accent fill | derived #006CDA / #006ADE | the accent | sash-ui/src/theme.rs |
| sash-ui text on accent | white 92% | #14181B (light #FFFFFF) | sash-theme/src/lib.rs |
| sash-ui hover / pressed fill | the next surface | overlay 5% / 8% | sash-ui/src/theme.rs |
| sash-ui hovered edge | ink at 10% | hairline (#2B3238; light #DCE0E5) | sash-ui/src/theme.rs |
| sash-ui focus ring | 2 px, 1 px off | 2 px, 3 px off (`FOCUS_RING_WIDTH`, `FOCUS_RING_OFFSET`) | sash-theme/src/lib.rs, sash-ui/src/ui.rs |

    - Render time (release, headless NVIDIA, 300 whole frames per run, radius 13; before = e28920f in a worktree, runs alternated before, after, before, after; then `gpu_dim_cost` twice; budget 4.17 ms):

| Output | Scene | Before p50 / p95 / p99 (us) | After, dim on | After, dim off |
|---|---|---|---|---|
| 5120x1440 | 10 windows with bars | 710-729 / 1920-2024 / 2117-2193 | 784-799 / 1959-2072 / 2154-2383 | 702-713 / 1924-1999 / 2083-2264 |
| 3440x1440 | 10 windows with bars | 628-637 / 1869-1902 / 2071-2141 | 672-690 / 1920-2043 / 2131-2309 | 620-637 / 1874-1952 / 2122-2212 |
| 5120x1440 | 10 tiles with gaps | 316-329 / 363-676 / 1618-1680 | 364-376 / 426-495 / 1710-1878 | 320-332 / 405-447 / 1653-1735 |
| 3440x1440 | 10 tiles with gaps | 273-285 / 323-457 / 1618-1647 | 304-316 / 382-548 / 1673-1714 | 276-287 / 366-482 / 1692-1856 |

    - With the dim off the new decorations cost the same as the old ones (within the spread between runs). The dim (nine dimmed windows, each one shape-clipped fill over its client area) costs about 75 to 90 us at p50 at 5120x1440 and 40 to 55 us at 3440x1440 for the windows with bars, 40 to 50 and 25 to 30 us for the tiles; p95 and p99 move by up to about 50 to 100 us, inside or near the spread.
    - Values in code that docs/design.md does not have (not changed; for the owner): the resize zones (6 px inside the outline, 16 x 16 at the corners); the snap triggers (8 px, 64 px corners) and edge snapping (12 px); the 64 px visibility rule and minimum tile (the spec's minimum tile 233 x 144 is not built); keyboard steps (40 px) and the cascade (32 px); the cursor size 24 (the spec leaves 21 or 34 open); sash-ui's button height 32, padding 12, icon 16, radius 0.25 x the shorter side (the spec: 0.236, at most 21); the glyph shapes' proportions (Tabler's 24 px grid); the clear colour is the page token until a wallpaper exists; the fixed-size fullscreen backdrop is opaque black; the snap preview's 12% / 60% / 1 px and the title reserve 3 x 34 + 8 come from the brief, not the spec.

### M18c: spec alignment (owner; rules in CLAUDE.md, "Spec alignment (M18c, owner)")

- Confirmed by the owner after M18b: a hovered button's glyph is the text token in both focus states (the secondary token fails 3:1 on the close square); the outline is the outline token drawn over the bar tone, made opaque.
- Appearance: "Automatic" means dark until a settings source exists (sash-theme's `Appearance::mode`). The settings-protocol milestone must expose the appearance to apps, not only to sash-wm and sash-ui: the browser follows it (and so do other apps through the usual portal or setting), so automatic, light and dark stay in step everywhere.
- Minimum tile 233 x 144 (docs/design.md, "Interaction constants"): defined as `layout::bsp::MIN_TILE_SIZE` and NOT enforced until M19 (where a new tiled window goes: the other axis is tried, else the window floats). The tiled-resize floor `MIN_TILE` (64 px per axis, M6) is a different rule, not in the spec, unchanged.
- The SVG time budget is deterministic (step 1): the converted tree may hold at most 20 000 nodes, 50 000 path segments, 64 isolated layers and 16 filter primitives (clip paths and masks counted); refused as over budget before drawing. The wall clock is a 5 s guard only. Found: `extreme_geometry_never_crashes` failed once under load in M18b because the parse was timed before the deterministic size check.

- sash-ui metrics (step 3): buttons 34 high, padding 13 (`PLATE_PADDING` 21 for the dock and the Recent plate, not used yet), icon sizes 15 / 21 / 24 (`ICON_TITLE_BAR`, `ICON_SEARCH` and `ICON_FOOTER`, `ICON_TRAY`; a button's icon defaults to 21), radius `min(shorter side x 0.236, 21)` (`ui::radius`), `PANEL_RADIUS` 34 for the dock and the launcher panel (not used yet). The focus ring's corners are concentric with the widget's (its radius plus the ring's outset). The widget goldens now cover dark and light at 1, 1.5 and 2 (light was 1 only); the icon contact sheet's size follows the button metrics. The contrast tests stay green: no pair fails.

| Constant | Old | New | File |
|---|---|---|---|
| Resize zone (`ZONE`) | 6 | 8 | sash-wm/src/layout/decor.rs |
| Corner zone (`CORNER`) | 16 x 16 | 21 x 21 | sash-wm/src/layout/decor.rs |
| Snap corner trigger (`CORNER_TRIGGER`) | 64 | 55 | sash-wm/src/layout/snap.rs |
| Snap edge trigger (`EDGE_TRIGGER`) | 8 | 8 (unchanged, now in the spec) | sash-wm/src/layout/snap.rs |
| Edge snap distance (`EDGE_SNAP`) | 12 | 13 | sash-wm/src/layout/snap.rs |
| Visibility rule (`MIN_VISIBLE`) | 64 | 55 | sash-wm/src/layout/geometry.rs |
| Keyboard move and resize step (`STEP`) | 40 | 34 | sash-wm/src/layout/monitor.rs (and the 8 keybind descriptions, docs/keybinds.md) |
| Cascade (`CASCADE_STEP`) | 32 | 34 | sash-wm/src/layout/floating.rs |
| Minimum tile (`MIN_TILE_SIZE`) | none | 233 x 144, defined, enforced from M19 | sash-wm/src/layout/bsp.rs |
| SVG budget | 50 ms wall clock (`BUDGET`) | work caps (`MAX_TREE_NODES` 20 000, `MAX_PATH_SEGMENTS` 50 000, `MAX_LAYERS` 64, `MAX_FILTER_PRIMITIVES` 16) and a 5 s guard (`GUARD`) | sash-ui/src/icon/svg.rs |
| Button height (`BUTTON_HEIGHT`) | 32 | 34 | sash-ui/src/tree.rs |
| Button padding (`BUTTON_PADDING`) | 12 | 13 (`PLATE_PADDING` 21 new) | sash-ui/src/tree.rs |
| Icon size (`ICON_SIZE`) | 16 | 21 default; `ICON_TITLE_BAR` 15, `ICON_SEARCH` / `ICON_FOOTER` 21, `ICON_TRAY` 24 new | sash-ui/src/tree.rs |
| Radius | 0.25 x the shorter side (`RADIUS_FRACTION`) | min(0.236 x the shorter side, 21) (`RADIUS_FACTOR`, `MAX_RADIUS`); `PANEL_RADIUS` 34 new | sash-ui/src/ui.rs |

- Values still in code that docs/design.md does not have: the tiled-resize floor 64 px per axis (`MIN_TILE`, M6); the cursor size 24 (the spec: 21, 24 or 34, open); the glyph shapes' proportions (Tabler's grid); the fixed-size fullscreen backdrop (opaque black); the page token as the background until a wallpaper exists; the snap preview's 12% / 60% / 1 px and the title reserve 3 x 34 + 8 (from the M18b brief); the sash-ui icon gap 8 is in the spec ("gap 8"); the SVG work caps are limits, not design values.

### Cursor size setting (owner, after M18c; docs only, built with the settings milestone)

- A new setting in the input group of the closed settings list, per user: **Cursor size: medium (default, 24), large, extra large.** Recorded in docs/design.md ("Interaction constants"; the Open line now reads "cursor size default 24, now a setting").
- The sizes come from what the Adwaita cursor theme ships. Read from the Xcursor files' tables of contents: Arch's adwaita-cursors 51.0 (63 entries, 35 files) and trixie's adwaita-icon-theme 48.1 (62 entries, 35 files, read from the .deb in a debian:trixie container) both ship every cursor at 24, 30, 36, 48, 72 and 96 px, the same in every file. Nothing is below 24, so (owner's rule) there is no "small": the choices are medium 24 (default), large 36 and extra large 48.
- Bitmaps are never scaled. At an output scale from 1.25 to 2 the next shipped size at or above size x scale is used, so the apparent size holds:

| Setting | x1 | x1.25 | x1.5 | x1.75 | x2 |
|---|---|---|---|---|---|
| Medium | 24 | 30 | 36 | 48 | 48 |
| Large | 36 | 48 | 72 | 72 | 72 |
| Extra large | 48 | 72 | 72 | 96 | 96 |

- Clients that use the cursor-shape protocol (wp_cursor_shape_v1) follow a change immediately: sash-wm draws their cursor from the theme. Clients that draw their own cursor surface (libwayland-cursor, most toolkits without cursor-shape) read XCURSOR_SIZE (and XCURSOR_THEME) when they start, so they show the old size until they are restarted; this is documented for users in Settings next to the choice. The dock and the launcher start apps with a clean environment (M17), so they pass XCURSOR_SIZE and XCURSOR_THEME=Adwaita in it. XCURSOR_SIZE is always the setting's LOGICAL size (24, 36 or 48), never the scaled size from the table above: toolkits multiply it by the output scale themselves, so a scaled value would be scaled twice. The scale table applies only to the cursors sash-wm draws (for cursor-shape clients and its own).
- Today: the size is the constant 24 (M11a), with XCURSOR_THEME and XCURSOR_SIZE overrides in debug builds only. Nothing changes until the settings milestone. CLAUDE.md's list of the future input group ("Settings and configuration") names the cursor size (owner, after M18c).

### M19: focus follows the cursor, placement at the pointer (investigation; owner decides; no code)

The report is docs/m19-investigation.md: tables A to E and eight questions for the owner.

- **Today:**
  - Pointer motion never changes focus. Focus changes on map, click, keybinds, close and mod+Tab, and always raises.
  - Rule A splits the cell under the pointer along its longer side, with the new window as the second child. A pointer that never moved counts as no pointer.
  - Nothing re-evaluates the pointer after a layout change. A click without motion after a swap or a refill is delivered to the surface that was under the pointer before (an existing defect, fixed in M19a by a pointer refresh after each arrange).
  - The xdg `activated` state is never sent.
- **Measured** (release, headless, 5120x1440, 10 windows): a motion event costs 5.4 µs p50 and 8.4 µs p99 tiled, 3.8 and 5.6 µs floating; a focus change 7.0 µs p50. At 1000 Hz that is about 0.5% of a core. M19 adds one `window_at` per motion (+0.5 µs).
- **Proposal:**
  - **Focus:** changes when one real motion crosses into a different window, comparing the window under the old and the new position at the current geometry. No raise, never ending fullscreen.
  - **Holds:** grabs (move, resize, drag and drop, a held button), a grabbed popup chain, a layer surface holding the keyboard, mod+Tab, later the lock.
  - **Placement:** a pure `drop_side` (diagonals plus a 23.6% centre zone, 50:50, the new window first on the left and top); the minimum of 233 x 144 on the visible rectangle through `gaps::visible`, trying the other axis, else floating. MIN_TILE (64) is replaced by MIN_TILE_SIZE plus the client's own minimum for tiled resizes.
  - **Drop into tiling:** a new interaction (today a dragged tile floats), its trigger for the owner.
- **Steps:** M19a focus, M19b placement, M19c drop. Each with the standard checks, a report and a STOP.
- **Owner answers (M19a brief):**
  1. The centre zone is a box 23.6% wide by 23.6% tall, centred in the tile.
  2. Focus moves on a real motion that ENTERS a window other than the focused one, from a window or from a gap. Re-entering a window after a keyboard focus move refocuses it.
  3. Layer surfaces inside the usable area count as outside (the focused tile is used).
  4. When the area shrinks below the minimum, the newest tiles float. They return only if untouched (not moved, resized or clicked while floating), and are never closed.
  5. A drag that starts on a tile in a tiled-mode area re-tiles at the pointer, with a preview. Shift at release, or mod+F, floats instead (M19c).
  6. The minimum is measured on the visible rectangle.
  7. Send the xdg activated state with focus, in M19a.
  8. A mod+Tab cycle holds focus against the pointer until mod is released and the first real motion after it.
  - Also: pointer focus never raises and never ends fullscreen; raising happens on click only.
- **Interim focus-steal guard (owner, M19a; replaced by xdg-activation tokens in E5):**
  - A window that maps within 377 ms (`focus::TYPING_GUARD`) of a keystroke delivered to a client maps unfocused and not activated. It keeps its place: the placement is unchanged.
  - **What counts (owner, after M19a):**
    - Only keystrokes delivered to clients count: compositor keybinds never do, and modifier keys alone do not either (Alt and Super are delivered around every chord).
    - Found by the test that a chord spawning a client lets it take focus: the first version counted every key event, so a window started by mod+Return mapped unfocused.
  - **The spawn exemption (owner, second follow-up):**
    - Only a keybind that spawns a client creates it; focus, move, resize and other chords create none. Today that is mod+Return, in debug builds only; release builds have no spawning keybind until the recovery terminal (E6).
    - It lets the first window to map within 13 s (`focus::SPAWN_EXEMPTION`) take focus despite the guard. That map consumes it, expired or not.
    - A keystroke delivered to a client before anything maps cancels it.
    - In practice it only matters for a window mapping within 377 ms of the typing that came before the chord: any typing after the chord cancels it. The 13 s bound keeps a spawn that never maps from exempting an unrelated window later.
  - **Process ancestry (SO_PEERCRED pid descending from the spawned pid): investigated, not built.** It would be simple to write but is not robust; it fails in the cases that matter:
    1. Single-instance apps map their window from a process that already ran: Firefox hands a new window to the running instance through its remote protocol, footclient asks a running `foot --server`, and D-Bus-activated apps are started by the bus.
    2. Launches that detach: the planned dock launch (docs/m16-investigation.md, C: setsid, the launcher reaps the child at once) and `systemd-run --user` re-parent the app away from what was spawned, so the ancestry chain is broken. A parent that exits before the map has the same effect.
    3. A pid is not proof of anything: the trust rules use the socket, never a process id (CLAUDE.md, "Trust and spawning"), and pids are reused.
    - Its failure is the safe direction (no exemption, so the window maps unfocused), but the exemption would then miss exactly the apps people start most.
    - The right mechanism is the xdg-activation token in E5, which single-instance apps forward. So: the timeout only.
  - The owner may delete this step.
- **M19a done, waiting for the owner (no tag).** `sash-wm/src/focus.rs`:
  - **The rule:** one real motion that enters a window other than the focused one focuses it, from a window or a gap.
    - The window under the old position is taken at the current geometry: the window found at the last motion, unless a layout change or any surface commit happened since (a generation counter), then a new hit test.
    - The startup position counts as no position, as for rule A.
  - **Holds:** a pointer grab (move, resize, drag and drop, a held button), a mod+click still held, a grabbed popup chain, a layer surface holding the keyboard, a mod+Tab cycle until mod is released and the first real motion after it.
  - **Pointer focus** (`MonitorLayout::pointer_focus`) records history, never raises and never replaces a fullscreen window. It runs no arrange (no geometry changes): the keyboard, the activated state and a redraw follow.
  - **The xdg activated state** is in every configure (`Sent::activated`): set on the window with keyboard focus (the layout's focus when no layer surface holds the keyboard), cleared on the others. `sync_keyboard_focus` sends it when it changes outside an arrange (a layer surface takes or gives back the keyboard, a mod+Tab step).
  - **The pointer refresh:** after every arrange and window commit, an idle callback gives wl_pointer to the surface now under a still pointer (leave and enter, or a motion if its surface moved), with the hover and the cursor. It is not a real motion and never moves keyboard focus. It is skipped during grabs and before the pointer first moved.
    - This fixes the old defect: a click without motion after a swap went to the surface that was there before.
  - **The pointer follows focus moves (owner, 2026-12-20; superseding "there is no pointer warp" above):**
    - When mod+arrows move the keyboard from a tile to another window (`focus_tile_toward`, the cross-monitor entry and wrap included) or mod+Ctrl+arrows focus another monitor's most recently focused window, `Sash::pointer_follows_focus` (focus.rs) puts the pointer at the centre of the new window's visible rectangle (`shown_rect`), taken over its part inside the usable area (wholly outside: the nearest point of it), then kept on the monitors.
    - It is not a real motion: the moved flag stays, `Focus::under` and the pointer target become the new position's window, so focus follows the cursor never acts on it, and a later real motion that stays inside that window enters nothing. The client under it gets wl_pointer leave, enter and motion like the pointer refresh; decoration hover and a cursor frame (DRM: the plane or the composited arrow, on the monitors left and entered) follow. Recorded as `pointer_follows_focus` (the window id only).
    - Not when the focus did not change (no target, a floating window's snap keys, an empty monitor), while a pointer lock or confinement is held (asked before the move, as the constraint ends with the keyboard), during a pointer grab, or while locked.
    - Nested: only sash-wm's own pointer moves; the host's cursor stays where it is and the next host motion brings the pointer back to it (known limit).
    - Not in scope (could follow): Alt+Tab, mod+1..9, closing a window, a token's window taking focus.
  - **The setting:** `Focus::follows_pointer`, default on. Debug builds only: SASH_DEBUG_FOCUS_FOLLOWS_POINTER=0 (absent from release, tools/check-release.sh).
  - **Test harness:** starts with the setting off and no typing guard, as with gaps and radius.
  - **Recorder and replay:** the recorder's layout snapshot carries `focus_follows_pointer`. A replay applies it, and bundles without it (before M19) replay with it off: the NVIDIA fixture matches 13 of 13; forced on, 11 of 13 differ.
  - **Real clients** (tools/measure/run-activated.sh: the headless harness, foot showing only `sleep`, Firefox on about:blank through start_firefox with software rendering into wl_shm; the pictures stay in the scratchpad):

| Client | Pointer focus (keyboard and activated) | Activated cleared, keyboard kept | Keyboard taken, activated kept |
|---|---|---|---|
| foot 1.28.0 (Arch) | cursor solid when focused, hollow when not (40 px) | nothing changes | cursor hollow (40 px) |
| Firefox 159.0.1 (Arch, about:blank) | 49 364 px change in the top 80 rows | the inactive look: lighter tab strip, greyed toolbar icons (34 445 px, rows 0-73) | the address bar loses its focus ring (14 942 px, rows 48-79) |

  - **Targets (owner, after M19a):** under 10 µs p99 per motion, and under 55 µs p99 per focus change. Both are met below: 9.01 µs per motion and 16.93 µs for a motion that changes focus (10 tiled).
  - **Measured** (release, headless, 5120x1440, gaps 13/8, radius 13, 200 000 motions sweeping the output; `bench_pointer_focus`):

| Scene | Every motion p50 / p95 / p99 | Motion without a focus change | Motion with a focus change |
|---|---|---|---|
| 10 tiled | 5.38 / 6.03 / 9.01 µs | 5.38 / 5.91 / 8.15 µs | 9.54 / 12.11 / 16.93 µs (n 1327) |
| 10 floating | 3.91 / 4.32 / 6.72 µs | 3.90 / 4.24 / 5.70 µs | 7.05 / 9.16 / 11.32 µs (n 1327) |

  - **Before the fixes:** a first version with two extra hit tests per motion and a full arrange per focus change measured 8.99 / 10.33 / 16.21 µs per motion (10 tiled) and 17.57 / 23.59 / 34.87 µs with a focus change. Today's code before M19a: 5.4 / 5.8 / 8.4 µs per motion.
  - **Multi-monitor focus has no test yet:** sash-wm has one output (hotplug of others is out of scope since M9). The rule uses global coordinates only; a test comes with a second output.
- **M19b rules (owner, M19b brief; recorded before the code):**
  1. **The zone function** `drop_side(visible, x, y)` works on the tile's VISIBLE rectangle (its cell through the gap function) and returns left, right, top, bottom or centre.
     - A centred box 23.6% of the width by 23.6% of the height is centre.
     - Otherwise the nearest edge, in units of the rectangle's width and height, picks the side: the diagonals divide the rectangle.
     - Exact ties on a diagonal go to top or bottom.
     - A tie between top and bottom (the middle row) goes to bottom, and one between left and right (the middle column) to right. Both can only happen inside the centre box, so they do not arise; they are documented so the function is total.
     - The point is a pixel centre (x + 0.5, y + 0.5). Exact integer arithmetic, no floating point.
     - A point in a gap lies outside the visible rectangle, and the same comparison gives the side the gap is on.
  2. **Splits are 50:50** (the first child gets the floor).
     - Left and top: the new window is the first child.
     - Right and bottom: it is the second child.
     - Centre: the longer side is split (width >= height: side by side), with the new window second.
  3. **The target tile, in order:**
     - pointer never moved: the focused tile;
     - pointer over a layer surface drawn above the windows (the dock, the launcher), or outside the usable area: the focused tile;
     - otherwise the cell containing the pointer. Cells cover the usable area exactly, so a pointer in a gap uses the cell the gap belongs to.
     - "The focused tile": the focused window if it is tiled; else the most recently focused tiled window (a floating window has focus); else the last tiled leaf; with no tiled window, the new window fills the usable area.
     - Every fall-back splits as centre.
     - Floating windows are never targets (the tile beneath is used).
     - Dialogs, windows with a parent and fixed-size windows keep the float rules and are never placed by this. In the floating default mode, a new window's placeholder goes next to the focused window, as before.
  4. **The minimum tile** MIN_TILE_SIZE is 233 x 144, measured on the VISIBLE rectangle (the gaps do not count), through the one gap function.
     - **At insertion,** both new tiles must hold it. The new window must also hold its client minimum plus its 1 px border on each edge, and the split tile its own.
     - If the chosen split does not fit, the other axis is tried on the same tile: the side comes from the pointer's half on that axis, and a centre or fall-back pick puts the new window second.
     - If that fails too, the new window floats (client size, cascaded). It does not return by itself; mod+F tiles it when it fits.
  5. **The M6 64 px tiled-resize floor is removed.** A divider (keyboard or mouse) stops where a tile on the shrinking side would go below 233 x 144, or below its client's minimum plus border where that is larger. A tile already smaller than that (a client that raised its minimum after mapping, which stays tiled and clipped: known limit) may not get smaller.
  6. **Tiling an existing window** (mod+F, tile-all, a window that stops being forced) happens only if every tile still fits. Otherwise that window stays floating. Tile-all tries the windows oldest first.
  7. **When the usable area shrinks** (dock moved, output resized, a panel appears) and the tiles no longer hold 233 x 144:
     - The newest tiles (by when they opened) float, one by one, until the rest fit; none is closed. They float from their visible rectangle and keep their leaf as a placeholder (lossless toggling).
     - Client minimums are not part of this check: a client whose minimum rose after mapping could otherwise float every tile.
     - They return when there is room again: after an area change or a close, newest-floated first, each only if every tile then fits. The first that does not fit stops the return.
     - Only windows untouched while floating return. Touching means a move or resize (mouse, keyboard or client request), a snap, maximize, fullscreen, a click on it, or mod+F. Pointer and keyboard focus do not count, nor does a client changing its own size.
- **M19b done, waiting for the owner (no tag).**
  - **Confirmed by the owner after M19b (as built, no code change):**
    - Bundles without the `"placement"` field replay with rule A and no minimum tile, in test builds only; the NVIDIA fixture is kept.
    - Client minimums stay out of the shrink rule (they count at insertion and stop dividers; a minimum raised after mapping stays clipped).
    - A window that floated at insertion because nothing fitted does not return by itself; mod+F tiles it when it fits. Only shrink-floated windows return.
  - **Code:**
    - `layout/placement.rs`: `drop_side`, pure integer arithmetic, and `other_axis`.
    - `BspTree::insert_split`: either axis, the new window first or second. `set_split_first` is now unconstrained within the split, and `split_first` reads a divider.
    - `MonitorLayout`:
      - `place_tiled` (the target, its fall-backs, both axes, else floating);
      - `required` and `holds_minimum` (MIN_TILE_SIZE, or the client's minimum plus the border, on the visible rectangle through `inset`, the one gap function);
      - `move_split`: dividers by keyboard and mouse. It searches between where the divider is and where it was asked to go, because tiles shrink monotonically as it moves;
      - `try_tile` (mod+F, tile-all oldest first, a window that stops being forced);
      - `fit_tiles_to_area`, after an area change, a gap change and a close;
      - `touch`.
    - Compositor: no pointer over a layer surface above the windows (`layer_above`); `touch` on drags, clicks and decoration presses.
    - `MIN_TILE` (64) and the tree's `min_length` are removed.
    - A first window that does not hold the minimum (an output smaller than 259 x 170 with the gaps) floats.
    - A gap change (the debug overrides) runs the shrink rule too, because larger gaps shrink every visible rectangle.
    - The layout invariant gained "every tile holds 233 x 144 visible".
  - **Replays:**
    - New bundles record `"placement": "m19b"` in their layout snapshots.
    - A bundle without it replays with rule A (longer side, new window second) and no minimum tile, as recorded. This is compiled into test builds only (`MonitorLayout::set_rule_a`), not into sash-wm.
    - The NVIDIA fixture matches 13 of 13 again. Under the M19b rule its first windows go elsewhere, and 12 snapshots differ.
  - **Tests:**
    - The zone function: 4 unit tests and 3 property tests:
      - square tiles rotate and mirror, with diagonal ties to top/bottom;
      - the centre box has its size and symmetry, and every point gets one deterministic result;
      - the nearest edge wins.
    - `tests/placement.rs`, on four 800 px columns at 3200 x 1200 with the real gaps:
      - each zone (top of column 3, left of column 2, right of column 1, bottom of column 4, centre, the inner and the outer gap);
      - never moved; a panel and a layer surface above the windows;
      - the other axis and the float fall-back;
      - dividers at 233 and at a client minimum (keyboard and mouse);
      - the shrink and the return, with a touched window that stays floating;
      - after every step the layout invariants and the physical gaps at scales 1, 1.25, 1.5, 1.75 and 2.
    - **Mutation:** turning the diagonal comparison around (`vertical >= horizontal`) fails 8 tests (3 unit, 5 harness).
  - **Tests changed by the rules:**
    - two rule-A harness tests (the new window now goes on top of tile 1 for a pointer at (100, 100));
    - the property tests' expectations: the split target, a toggle or tile-all refused when it does not fit, and lossless toggling, where a window that fits only in one of the areas may be floating at one end;
    - three unit tests on outputs too small for the minimum (3x2, and three columns at 800x600);
    - the rounded-tiles goldens, redrawn at 800 x 480 because their 400 x 240 scene had tiles under the minimum (looked at: rounded corners, the ring on every edge, even gaps).
- **M19c rules (owner answer 5 of the M19a brief; the details are Claude's recommendations, accepted by the owner after M19b; recorded before the code):**
  1. **Which drags:** a move (mod+left-drag or a client's xdg_toplevel.move) that starts on a tiled window while the monitor's default mode is tiled. The window floats on press, as before (its sibling takes the space), and follows the pointer.
  2. **On release** it is tiled again at the pointer by the M19b rules: the target cell (a gap uses its cell; over a layer surface above the windows or outside the usable area, the focused tile, which here is the most recently focused tiled window), `drop_side` on its visible rectangle, 50:50, the minimum tile with the other-axis fall-back. With no other tile it fills the usable area.
  3. **Back where it came from:** a release inside the window's visible rectangle at the press puts it back in its own leaf; the tree is exactly as before the drag.
  4. **No room:** if neither axis fits (or the window's own leaf no longer fits), the window stays floating where it was dropped and nothing else changes. It does not return by itself.
  5. **Snap zones win:** a release in a snap zone (the triggers at the true screen edge) snaps the window, as before.
  6. **Floating instead:** Shift held at release floats the window where it was dropped (Shift still turns edge snapping off during the drag). mod+F during the drag switches between "tile at release" and "float at release"; the window is not tiled in the middle of the drag.
  7. **The preview:** while the release would tile the window, the snap preview (the accent fill and edge, rounded) shows the visible rectangle it would get, computed by the same code as the release. Shift held, "float at release", or no room: no preview. A snap zone shows its own preview.
  8. Drags of floating windows, resizes, and every drag in the floating default mode are unchanged. Forced-floating windows are never tiles, so never re-tiled.
  9. **Recorder and replays:** layout snapshots record `"placement": "m19c"`. Bundles recorded with `m19b` or without the field replay without the drop rule (test builds only).
- **M19c done, waiting for the owner (no tag).**
  - **Code:**
    - `MonitorLayout::plan_drop` works out a drop on a copy of the layout: its own visible rectangle at the press → `try_tile` (its leaf); else out of its leaf and in again through `place_tiled` (the M19b rules), kept only if it ends up tiled and every tile fits. `drop_preview` and `drop_tile` both use it, so the preview is exactly the result.
    - The window's last floating rectangle (for a later mod+F) stays what it was before the drag.
    - `windows.rs`: a move drag that floats a tile in the tiled default mode carries a `Retile` (its origin, float at release); `drag_preview` (the zone's, else the drop's; none with Shift or float at release); `toggle_drop` (mod+F during such a drag); `end_drag` snaps in a zone, else drops unless Shift is held or float was chosen. Over a layer surface above the windows the drop uses the focused tile, as for a new window.
    - The recorder writes `"placement": "m19c"`; replays of older bundles run without the drop rule (`set_no_drop_rule`, test builds only). The NVIDIA fixture still matches.
  - **Measured** (release, 10 tiles at 5120x1440, the real gaps): the preview costs 2.5 µs p50 and 3 to 4.3 µs p99 per pointer motion (three runs), only while a tile is dragged (`bench_drop_preview`).
  - **Known detail:** the preview follows Shift on the next pointer motion, not on the key press itself.
  - **Tests:**
    - `tests/placement.rs`: drop into the top half of column 3 and the left part of a wide tile, with the preview equal to the result; a release inside its own rectangle at a point where the zones would give a different tree restores the exact tree; a snap zone wins; Shift (no preview, floats); mod+F once (floats, never tiled mid-drag) and twice (tiles); the floating default mode unchanged; no room (a client minimum raised after mapping): no preview, floats where dropped. Invariants and the physical gaps at five scales after every step.
    - Property test: a `DropDrag` operation (a random point or a point in its own rectangle) in the random sequences: the preview exists exactly when the drop tiles, equals the tile's visible rectangle, the window holds its minimum, its own rectangle restores the tree, otherwise it stays floating.
    - **Mutations:** the own-rectangle check reversed fails 3 harness tests and 5 property tests; the preview ignoring mod+F fails 1 harness test.
  - **Tests changed by the rules:** four drag tests of floating moves (`client_move_request_floats_and_moves_a_tiled_window`, `mod_drag_moves_and_resizes_without_reaching_clients`, `moving_keeps_the_size_the_client_settled_on`, `pointer_grabs_hold_focus`) hold Shift at release so the window stays floating; their assertions are unchanged.
- **Interim state (owner, M19 brief), until E5/E6:**
  - The rule that only user-started windows (an xdg-activation token from sash-shell) are placed at the pointer and take focus needs the shell. Until then every new tiled window is placed at the pointer and takes focus when it maps, as focus-at-map does today (M9e).
  - **Known risk, focus stealing:** a window the user did not start takes the keyboard when it maps. Examples: a client opening a second window by itself, a slow app mapping long after its launch, or anything that maps while the user types. Keys meant for the old window, passwords included, go to the new one, and the user's tile is split under the pointer without their asking.
  - Nothing mitigates this before E5.

### Usable desktop (owner, 2026-12-02): roadmap, checklist, decisions

**Mandate (owner, 2026-12-02):** back up the current build, then finish the core desktop: a fully usable window manager with the shell (dock, launcher), wallpapers and a comprehensive Settings app, looking like docs/design.md and docs/design-reference/, with the most efficient, most secure and most integrated choices; at most 2-3 subagents with fitting models. Claude makes the design decisions and logs them here for the owner to review afterwards. **Still gated by the owner:** new third-party crates and deny.toml exceptions, settings outside the closed list, CLAUDE.md edits, tags, sudo, anything on the real display. Those are designed around and batched as questions; never crossed quietly.

**Backup:** `backup/m19c-2026-12-02` (pushed; 11f3b3c) and `~/.cache/sash/backups/2026-12-02-m19c/` (git bundle of every ref, the host release binary, the trixie-built ISO, SHA256SUMS).

**Per step:** rules here first, then code, tests, tools/check-all.sh green, push; green commits listed for the owner to tag. No waiting for approval between steps (owner, 2026-12-02).

**Checklist** (updated every step):
- [x] D1 E4: .desktop parsing (sash-shell crate, library part; written by a Sonnet subagent in a worktree, reviewed and merged by Claude). `sash_shell::desktop`: `parse`, `scan` (XDG data dirs, shadowing, Hidden, OnlyShowIn/NotShowIn, NoDisplay flagged, symlink loops, depth 8), `data_dirs`, `Exec` (spec quoting, field codes, argv without a shell), `try_exec_ok`, actions, locale matching. Limits: 64 KiB per file, 4096-byte lines, 256 keys per group, 64 groups, 32 actions, 4096 entries, 256 list items. Displayed strings are `ClientText`; Debug output is redacted (a leak test). 26 tests including property tests (arbitrary bytes, line soups and Exec strings never panic; quoted-argument round trip). Spec calls: Exec is unescaped as a string first, then parsed; `%F`/`%U` inside a longer argument act like `%f`/`%u` and `%i` is the icon name (rejecting them would hide real apps); deprecated codes expand to nothing; a Hidden stub still shadows its id; invalid files claim no id. The crate is created at E4 (not E6) because the parser lives in it.
- [x] D2 E5 (sash-wm):
  - **Privilege roles** (`trust::Role`: Shell, Settings), decided by sash-wm when it starts a program. Layer-shell, the window list and `sash_shell_v1` are shell-only; the settings protocol (D5) is for the shell and Settings. The M13a test-only stand-in global is gone (the real window list replaces it; the release check now looks for the shell test client's marker).
  - **The window list:** ext-foreign-toplevel-list-v1 through Smithay; a window joins when it maps and leaves when it unmaps or is destroyed; titles (cut to 1024 bytes) and app ids (256) are sent when they change; never logged.
  - **`sash_shell_v1`** (protocols/sash-shell-v1.xml, version 1): `window_state` (focused, minimized, attention, fullscreen, maximized) after every layout or focus change and after the bind; `activate` (restores a minimized window, focuses, raises), `close`, `minimize`, `start_settings` (one instance, from the fixed list, Settings role, clean environment), `exit_session`, `get_dismiss_grab` (a press outside the shell's layer surface and its popups is not delivered; `dismissed`; a non-layer surface is a protocol error; at most 4), `toggle_launcher` (mod+Space).
  - **xdg-activation** (activation.rs): tokens from the shell or from the focused client with a serial are valid for 34 s, single use (Smithay ignores unknown tokens); a valid activation restores, focuses and raises; others mark the window as needing attention until it is focused. A shell token also exempts the first window to map from the typing guard.
  - **Minimize:** `MonitorLayout::minimize`/`restore` (decision 6); a minimized window is a placeholder or out of the floating stack, never focused or offered by mod+Tab; operations on it are refused until restored; restore goes by its mode now (forced or unforced meanwhile), a snapped window to its zone as it is now. The bar's third slot is the minimize button (glyph: Tabler's minus on the 24 px grid); mod+M minimizes.
  - **Programs** (programs.rs): the fixed list (`/usr/bin/sash-shell`, `/usr/bin/sash-settings`, `/usr/bin/foot` then `/usr/bin/x-terminal-emulator`), used only when the path, the file it resolves to and every directory above it are root-owned and writable by nobody else; debug builds: `SASH_DEBUG_PROGRAM_DIR` (proven absent from release builds). mod+Return starts the terminal from that list in every build (the approved recovery terminal), unprivileged, with a clean environment (`trust::clean_environment`: an allow-list plus `LC_*`, `XKB_DEFAULT_*`, `XDG_CURRENT_DESKTOP=Sash`).
  - **Keybinds added** (docs/keybinds.md regenerated): mod+M minimize, mod+Space launcher (global, so it also closes the launcher while that holds the keyboard); mod+Return is no longer debug-only.
  - **Tests:** `tests/shell_protocol.rs` (7: visibility by role; list, titles, app ids, state through focus, minimize, activate and close; the keybinds; the dismiss grab inside, outside and on a non-layer surface; shell tokens, single use, refused tokens and attention; a focused client's token), `the_minimize_button_minimizes`, minimize/restore in the random-operation property tests (they found three restore bugs: a window unforced while minimized, a snapped window after an area change, the no-room fallback), program-list unit tests. Goldens with the minimize glyph re-blessed and looked at (decorations dark/light at three scales, title bars).
  - **Found by the property tests, not caused by minimize:** a window floated by the M19b shrink rule returns when a panel appears, which the panel test did not expect; the test now leaves those windows out.
- [x] D3 E6:
  - **sash-ui:** `app::Runtime` (several layer surfaces on one connection, the panel's drawing rules per surface, the window list, `sash_shell_v1`, activation tokens, timers; the app acts through `Ctl` commands run after it returns); `Input::Text` and Backspace/Delete for text fields; tiles (`Node::tile`, captions, indicators: dot 5 px, accent pill 21 x 5), separators, the type ramp (`TextStyle`: 13/400, 13/600, 17/400, 17/500, 21/500, 34/600), a rounded panel background (`Ui::set_panel`), `Ui::natural_size`, `set_indicator`, `set_icon`; built-in glyphs in tiles sit on the stand-in plate (docs/design.md: ink gradient #1A1D21 to #0D0D0F, edge white 10%, highlight white 14%, glyph white 96%; tokens added to sash-theme) through a new gradient fill. `ClientText::cmp_caseless` and `contains_caseless` (sorting and search without giving the text back).
  - **sash-shell binary:** the wallpaper (background layer, the stand-in gradient), the dock (top layer, bottom edge, 97 high, 13 from the edge, zone 110, radius 34, opaque chrome; launcher, pinned apps, other running apps, separator, minimized windows, clock 17/500 over 13/400), launching with a token, a clean environment, its own process group, stdin/out/err to /dev/null, a working directory that exists, reaped. Pinned until the settings protocol: the first installed of foot/Console, Firefox/Chromium, Files, Text Editor. A click on the focused app minimizes it, on a running one activates the most recent window, else launches. The clock uses the C library's `localtime_r` (TZ, /etc/localtime; English names: known limit).
  - **sash-wm:** starts the shell before the event loop (programs.rs list, shell role, clean environment); restarts it after 0.5/1/2/4 s, at most 5 starts per 60 s, then gives up until mod+Shift+Return (`StartShell`, global; docs/keybinds.md regenerated).
  - **Tests:** `tests/shell_app.rs` (the real shell code in the harness: wallpaper 800 x 600, dock 97 high, 13 above the edge, centred, the usable area 110 less; a window of a pinned app shows the pill; a click minimizes it, its window tile appears after the separator, a click restores and focuses it); `the_real_shell_gets_privilege_and_the_apps_it_starts_do_not` (the required E6 real-process test: the built sash-shell binary started through spawn_privileged maps its dock; the app it launches from the dock lists wl_compositor but no zwlr_layer_shell_v1, ext_foreign_toplevel_list_v1 or sash_shell_v1); the dock golden (dark, scale 1, looked at); backoff and cap; clock formatting and the C library call; caseless text.
  - **Found by the real-process test:** a launch failed when $HOME did not exist (the working directory); it now falls back to "/".
- [x] D4 E7: the launcher.
  - **sash-ui:** a text field (`Node::text_field`: 55 high, radius 13, 21 px text, a search icon, the placeholder as its accessible name, at most 256 characters, Backspace, the caret at the end; typed text is the user's own, never logged; `UiEvent::TextChanged`), list rows (`Node::list_row`: icon 34, 17 px name, 13 px detail), plates (`Node::plate`: the raised fill, rounded by the chrome rule), scroll input (`Pointer::Scroll`, `UiEvent::Scroll`; the runtime turns wl_pointer axis events into it).
  - **sash-shell:** the launcher (987 x 610, radius 34, padding 34, overlay layer, exclusive keyboard, 21 above the dock; opaque): the search field; the pinned grid (5 columns, cells 124 x 152, icons 89 with captions); "All apps" (the listed apps by name, a row at a time on the wheel); search over names, generic names and keywords (caseless, giving no text back); the Recent plate (233 x 377, rows 55, "Today, 14:20" / "Yesterday" / a weekday / "7 Nov") with Clear; the footer (Files and Downloads when a file manager is installed, Settings when /usr/bin/sash-settings exists, Power: Suspend, Restart, Power off, Log out, Cancel; Restart and Power off ask first). It closes on Escape, the launcher keybind, a press outside it (the dismiss grab) and after starting something. Recents (recents.rs): the last 20 desktop file ids with times, `$XDG_STATE_HOME/sash/recents`, mode 0600 (directory 0700), written through a temporary file and a rename, bad lines skipped, ids validated (no paths). Power through `/usr/bin/systemctl`, no shell, a clean environment; Log out through `sash_shell_v1.exit_session`.
  - **Tests:** the launcher end to end (mod+Space opens it with the dock's pill; 987 x 610, centred, 21 above the dock's zone; typing filters, Enter starts the first result with a token and records it in Recent; a press outside closes it and reaches no window; Escape closes it); dead keys compose in the search field (us intl: dead acute then e is "é"); recents (limits, invalid ids, the 0600 file); the launcher golden (dark, scale 1, looked at).
  - **Found while testing:** a surface with exclusive zone 0 is placed inside the usable area, so the launcher's margin is 21 (the dock's zone is already left out), not 13 + 97 + 21.
- [x] D5 settings (with the wallpaper decoding of D6):
  - **`sash_settings_v1`** (protocols/sash-settings-v1.xml): every setting after the bind, then `done`; each change to every bound object; `set` from the Settings role only (others: `refused` read_only); unknown keys and invalid values refused, changing nothing. Visible to the shell and Settings roles only.
  - **Settings sash-wm honours** (settings.rs; string values from closed sets, pickers in Settings): `appearance` (automatic, light, dark; automatic is dark until a source exists), `accent` (teal, blue: sash-theme gained the blue variants `DARK_BLUE`, `LIGHT_BLUE`, `with_accent`), `effects.dim`, `default_mode`, `focus_follows_cursor`, `dock_position` (bottom, left, right; the shell), `wallpaper` (empty or an absolute .png/.svg path; the shell decodes it), and the input group: `keyboard.layout`/`keyboard.variant` (xkb names; a keymap that does not compile keeps the old one), `keyboard.repeat_delay` (250, 400, 600, 800, 1000 ms), `keyboard.repeat_rate` (15, 25, 40, 60), `cursor.size` (24, 36, 48), `pointer.speed` (quarters of libinput's -1..1), `pointer.natural_scrolling`, `pointer.tap_to_click` (the last three on DRM: applied to every libinput device and to new ones). No transparency, snap zones, keybinds or monitors controls yet (nothing honours them: no dead controls).
  - **The state file:** `$XDG_STATE_HOME/sash/settings` (default `~/.local/state/sash/settings`), "key=value", 0600 in a 0700 directory, temporary file and rename, line-by-line validation (defaults stand). Loaded and applied at startup (main.rs, before the shell starts); the tests keep no file unless they give a path.
  - **sash-ui:** the runtime binds sash_settings_v1 (`Event::Setting`, `SettingsDone`, `SettingRefused`; `Ctl::set_setting`); `Theme::with(mode, accent)`, `Ui::set_theme`; tile indicators on the outer edge for side docks (`IndicatorSide`, the pill turned upright); `sash_ui::wallpaper::load` (PNG with a side cap of 16384 and a 64 MiB file cap; SVG through the icon checks, shared as `icon::svg::parse`/`draw`; cover-fit, centred, bicubic; only the scaled picture kept); `Canvas::pixels`.
  - **sash-shell:** applies the settings on `done`: the theme (dock, launcher, wallpaper stand-in), the dock's edge (a new dock surface, a column on the left or right, 97 wide, zone 110 on that edge; the launcher beside it, vertically centred), the wallpaper (decoded at the output's size; a file that fails leaves the stand-in, never printing the path).
  - **Tests:** settings unit tests (every key round-trips, bad values refused and changing nothing, the file 0600); `settings_are_read_by_the_shell_and_set_by_settings` (visibility, the shell read-only, refusals, applied to sash-wm, sent to both, kept); `the_shell_follows_the_settings` (the dock moves left and the usable area follows, light, a PNG wallpaper loads); wallpaper loader tests (cover-fit, garbage, an external reference, wrong kind, missing file, an SVG covering the target).
- [x] D6 wallpaper: the background layer surface from sash-shell (D3), the stand-in gradient, the chosen PNG or SVG (D5). JPEG waits for Q1.
- [x] D7 Settings:
  - **sash-ui:** the runtime opens xdg-shell windows (`Ctl::create_window`, `WindowSpec`: title, app id, size, minimum size; server-side decorations requested, so sash-wm draws the bar; a configure without a size uses the asked size); layer-shell is optional (an app has none).
  - **sash-settings** (new crate, approved by name after M16): one window (960 x 640, at least 720 x 480), a sidebar plate of pages (Appearance, Desktop, Windows, Keyboard, Mouse and touchpad, About), each setting a picker (title 17 px, description 13 px secondary, choices as buttons, the chosen one the accent button), changes sent through `sash_settings_v1` and shown at once, nothing to save or confirm, Escape or the bar's close quits. Appearance (appearance, accent, the dim), Desktop (dock position; the wallpaper: Default plus PNG and SVG files found under /usr/share/backgrounds, /usr/share/wallpapers and ~/Pictures, at most 48, names as client text), Windows (default mode, focus follows the pointer), Keyboard (layout: a search over xkb's evdev.lst, the current one marked; repeat delay and rate), Mouse and touchpad (speed, natural scrolling, tap to click, cursor size), About. It follows the theme it sets. Started only by sash-wm (`start_settings`: the launcher's Settings pill and tile), with the settings role.
  - **Tests:** `settings_opens_a_window_and_a_click_changes_a_setting` (the real app on the settings role in the harness: a window, values from sash-wm, a click on "Light" changes sash-wm's appearance); goldens of the Appearance and Mouse and touchpad pages (dark, scale 1, looked at); the xkb list parser.
  - **Known limit:** the AccessKit adapter (Q2): the semantics tree and keyboard navigation are there, a screen reader cannot read them yet.
  - Investigation (owner asked, 2026-12-20): docs/accessibility-investigation.md. How Orca works on Wayland (AT-SPI on the a11y bus; its keys through the compositor's `org.freedesktop.a11y.KeyboardMonitor`, which libatspi 2.56 and Orca 48 in trixie use); AccessKit 0.25 / accesskit_unix 0.24.2 on the zbus 5.19 Sash pins (17 new crates, all on deny.toml's list; one idle thread per process until a screen reader turns `IsEnabled` on); what sash-ui's tree lacks (stable ids, roles, states, actions, text runs). Recommended: AccessKit in sash-ui; the shell serves the key monitor, only to the Orca sash-wm started (pidfd check), no printable keys while locked or in a first-party password field; a screen reader keybind (Super+Alt+S, also while locked) and an `accessibility.screen_reader` setting; steps A1 (Settings and the launcher) to A5 (the greeter). Waiting for the owner's answers (9 questions); nothing built.
- [ ] D8 snapped groups in floating mode (not started)
- [ ] D9 blur, shadows, grain (investigate first; not started)
- [x] D10 proof in the VM (tools/vm/desktop.py, release builds from the trixie container, the shell and Settings installed root-owned in the guest's /usr/bin): 7 of 7 checks: sash-wm starts the shell with the shell role and it keeps running; Super+Space, typing "foot" and Enter start foot from its desktop entry with a shell activation token; the launcher's Settings pill starts Settings with the settings role; the keyboard (Tab, Tab, Right, Enter) chooses Light and sash-wm keeps it in its 0600 state file; after a session restart the shell starts again and the setting holds. Screendumps looked at (wallpaper and dock; the launcher with results; foot with the dock's pill; Settings; light applied live to windows, dock and wallpaper; light after the restart). **Hardware unverified** until the owner runs it.
  - **Found in the VM:** the stand-in gradient showed 64 px steps (now drawn per pixel; a test checks neighbours differ by at most one level).
  - **Found while building the ISO:** tools/vm/build-iso.sh did not copy the new protocols/ directory and hid the failure (`| tail -1` without pipefail), so it wrote an ISO without binaries; fixed (protocols/ copied, `set -eo pipefail`). tools/check-release.sh does not build for trixie: it reads sash-wm from the last ISO. **The "trixie release build: GLIBC_2.39" lines in the check-all runs of D2 to D7 therefore described the M19c binary, not the new code;** the trixie build of the new code is verified from D10 on (rebuild the ISO before check-all after protocol or dependency changes).
- **Found by the final runs (fixed):**
  - The fresh clone's release run of `float_all_then_tile_all_is_lossless` found an M19b gap (the new minimize operations changed which random cases run): a window floated by the shrink rule returned to tiling during float-all and its split was resized. Float-all now counts as touching every window (it clears the shrink rule's mark), so nothing returns by itself after it; the case is kept as a regression seed.
  - The VM's renderer-recovery check (every swap failing) saw no timed retries once sash-shell was installed in the guest: a frame asked for during the backoff (the shell's first commits) was drawn at once, failed again and reached the rebuild and the give-up early. Both backends now hold frames while a retry is armed; the retry timer draws in full (the M11a rule).
  - The VM's titles check sampled the old reserved slot, which now holds the minimize glyph; it samples the 8 px margin after the three buttons.
  - tools/check-deps.sh allowed only `-p sash-wm` builds in build-iso.sh; the shell and Settings are each built with their own `-p` (no workspace build, no feature unification for sash-wm).
  - The VM scenarios shared state: desktop.py left `appearance=light` in the guest, so the full scenario's titles check compared against the dark bar. desktop.py now restores the guest when it ends; scenario.py starts from the default settings. Final VM runs: scenario 38 of 38, desktop 7 of 7.
- **Green commits for the owner to tag** (tools/check-all.sh passed on each): d1fb955 (D2), e7c2af0 (D4; D3's commit fec9c3e failed clippy, fixed in D4), be7882c (D5/D6), 0efc991 (D7). D10's commit follows with its own run.

**Decisions (Claude, under the mandate; for the owner to review):**
1. **Wallpaper is a background-layer surface drawn by sash-shell, not by sash-wm.** sash-wm holds DRM, input and every privileged socket and must never decode untrusted images (nor depend on resvg); a decoder bug then hits the shell, which sash-wm restarts. Cost: one 5120x1440 upload when it changes (3.7 ms p50 measured in E1), then a static texture. Formats: PNG and SVG (already in sash-ui). JPEG needs a new crate: known limit, asked. Cover-fit, never stretched (docs/design.md). Default: a labelled stand-in gradient from spec tokens (dark #15191C to the accent tile #163331, light #F3F5F7 to #DCEFEE); the reference photo has no known licence.
2. **Settings are kept by sash-wm only,** in `~/.local/state/sash/settings` (mode 0600, written atomically through a temporary file and rename, strictly validated, defaults on any error). This is compositor state, not a user config file: nothing else reads or writes it, and the Settings app changes it only through the protocol.
3. **Privilege gets a role per started program.** The shell's connection sees layer-shell, the window list, `sash_shell_v1` and issues activation tokens; the Settings connection sees only `sash_settings_v1`. Settings is started by sash-wm on the shell's request (`sash_shell_v1.start_settings`), since a child of the shell gets no privilege.
4. **Window list:** Smithay's ext-foreign-toplevel-list (the only one Smithay 0.7 offers) for titles, app ids and identifiers; the native `sash_shell_v1` for state (focused, minimized, needs attention) and actions (activate, close, minimize), keyed by the list's identifier. Titles and app ids stay untrusted everywhere.
5. **User-started windows:** an xdg-activation token counts as user-started when the shell issued it (a launch) or when it came from the focused client with its latest input serial (a link opened from a terminal); single use; expires after 34 s (the CLAUDE.md proposal). A window with such a token takes the pointer placement and focus when it maps; others open unfocused with needs-attention. The interim typing guard stays for windows without a token until it is shown to be redundant.
6. **Minimize** (open question b, recorded proposal): floating windows hide; a tile's leaf becomes a placeholder (its sibling takes the space). Restore: with the pointer over a tile, placed there by the M19b rules; otherwise (from the dock) back to its own slot.
7. **The launcher closes on a press outside** through `sash_shell_v1` (recorded recommendation A).
8. **Glass is opaque first** (the spec's reduce-transparency look: the chrome colour) until D9.
9. **No dead controls:** a Settings control exists only once sash-wm honours it (no transparency slider before blur).
10. **Recovery:** the terminal keybind (approved proposal A) and a shell-restart keybind; chords chosen against the table in D3.

**Questions for the owner (batched):**
- Q1 JPEG wallpapers need a decoder crate (zune-jpeg, MIT/Apache-2.0/Zlib, no dependencies): approve, or PNG and SVG only?
- Q2 AccessKit: CLAUDE.md says it is decided before the Settings app. The adapter (accesskit_unix) brings zbus and its async stack. Approve for the Settings app and the shell, or keep the semantics tree and record the adapter as a known limit?
- Q3 CLAUDE.md: approve sections recording the decisions above (drafted at the end of each step).
- Q4 tags for the green commits listed per step.

### Proposal: input settings on real hardware (owner decides; nothing implemented)

On DRM (M9), sash-wm reads keyboards and pointers through libinput and xkb itself, so it needs values for: keyboard layout (and variant/options), key repeat delay and rate, pointer speed (acceleration), natural scrolling, and tap-to-click on touchpads. The closed settings list has no input entries today.

- **Option A: add an "input" group to the closed settings list.** Five entries: keyboard layout (a picker of xkb layouts and variants), key repeat (delay and rate as pickers or sliders), pointer speed (slider), natural scrolling (on/off), tap-to-click (on/off). Edited by the Settings app through the settings protocol.
  - For: users with non-US layouts can type at all; touchpad users get the behaviour they expect; it matches every mainstream desktop.
  - Against: five new settings. It needs per-device rules later (a mouse and a touchpad often want different speeds), and it needs a layout list that maps xkb data to plain names.
- **Option B: fixed defaults, no settings.** The xkb layout comes from the system (Debian's /etc/default/keyboard, via the environment or localed), repeat 600 ms / 25 Hz (today's constants), libinput's default speed, natural scrolling off, tap-to-click on.
  - For: no new settings, nothing to build in Settings; the system-wide keyboard config already exists on Debian.
  - Against: no way to change anything from the desktop. Anyone whose preferences differ from the defaults (very common for scrolling direction and speed) has no recourse without editing system files, which contradicts "the compositor owns all settings" in spirit.
- **Middle ground to consider:** B now, with a fixed list of exactly which values would become settings under A, so the decision can be revisited at M9 when real devices exist.
- **Owner decision (after M8): the middle ground.** Fixed defaults now; the keymap honours the XKB_DEFAULT_* environment variables and reads nothing from system configuration (not /etc/default/keyboard, not localed); the "input" group joins the closed settings list when the settings protocol is built. Recorded in CLAUDE.md ("Settings and configuration").

### Mode selection (proposal after stage B; approved by the owner with additions, see CLAUDE.md)

The owner's monitor (probe after M9 stage B, `tools/drm-probe.py --all-modes`) is a 1190x340 mm (32:9) panel on HDMI-A-1. Its EDID preferred mode is 3840x1080@120, which is not its native resolution; Hyprland runs it at 5120x1440@240. The largest mode by pixel count is 3840x2160 (a 16:9 scaled mode), so "largest" is wrong too.

Proposed rule (no setting; "monitors" on the settings list overrides it later):
1. Ignore interlaced modes.
2. Native resolution: if the connector reports a physical size, the largest mode (by pixel count) whose aspect ratio is within 5% of the panel's physical aspect ratio. If none matches or the size is unknown (0x0 mm, as in VMs and some projectors): the preferred mode's resolution, else the largest mode.
3. At that resolution, the highest refresh rate, compared by the exact rate (pixel clock / (htotal x vtotal)), not the kernel's rounded value.
4. Ties: the first in the kernel's list.

On the owner's monitor this picks 5120x1440 at 240.000 Hz.

### Verification
Every milestone report includes: real command output (build/clippy/test), the trixie container build result,
measured numbers where relevant (startup time, frame time), and a nested run with named clients. I stop after each one for approval.

### Owner decisions
- Copyright holder stays "The Sash Authors".
- Install foot and wayland-utils. Install podman only if it's missing.
- cgmath advisory (RUSTSEC-2026-0196): ignored in deny.toml until Smithay drops cgmath.
- Nested window: title "Sash", app id "sash-wm".
- Redraw miss accepted as hidden-window behaviour (no frame callbacks); no code change.
- Floating a window: its sibling takes the space, and the window keeps a placeholder leaf.
- Closed settings list recorded in CLAUDE.md.
- M5 snapping stays a separate milestone.
- Identity: The Sash Authors <115245472+C1ht@users.noreply.github.com>. Remote: https://github.com/C1ht/sash.git (private).

## Hardware run of the desktop and animations (2026-12-10)

- **First run of the desktop on the hardware** (stage C, debug builds): works; sash-wm frames p50 0.46 ms, p99 1.1 ms at 5120x1440@240. The launcher took ~290 ms to appear: its CPU draw is ~245 ms with unoptimised dependencies, ~13 ms with them optimised, ~7 ms in release. Debug builds now optimise every dependency (`[profile.dev.package."*"] opt-level = 2` in Cargo.toml; the workspace's own crates stay debug builds).
- **Mouse drags above the top** (owner, rule in CLAUDE.md under "Floating (M4)"): mouse moves and top-edge mouse resizes may take a floating window's top edge above the usable area; only the visibility rule (55 px) holds there. Keyboard moves and resizes, restores, client size changes and area changes keep the top-edge rule and never push a dragged window further up; the same usable area re-applied moves nothing. Recorder snapshots carry `top_rule: "drag"`; bundles without it replay with the old rule (test builds only), as for M19's placement.
- **Real-shell test**: finds the sash-shell binary from cargo's JSON messages (the test binary's directory differs with the pinned 1.99.1 toolchain).
- **Animations**: investigated in docs/animation-investigation.md (no code). Proposal: logical state never waits, pointer-driven changes are not animated, idle 0 frames; durations 89/144/233 ms with one ease-out curve (values for docs/design.md, owner); window size changes draw the newest buffer scaled; closing windows and the launcher use a GPU snapshot; the launcher is animated by sash-wm, not redrawn by the shell; five steps; five questions for the owner.
- **Animations, step 1: window motion** (owner approved the report's five questions; rules in CLAUDE.md, "Animations (owner, 2026-12-10)"; values in docs/design.md, "Motion"). Built, pending approval:
  - `motion.rs`: each frame (`frame_started`) compares every visible window's outer rectangle with the last frame's; a change starts a track from the drawn rectangle to the new one (233 ms, keyboard move/resize steps 89 ms), cubic-bezier(0.2, 0, 0, 1). Jumps instead: during a pointer drag, entering or leaving fullscreen, a window seen for the first time, an output size change, the toggle off. While anything moves the next frame is requested; then nothing (idle 0 frames).
  - Drawing (`render.rs`, `Placed`): a moving window's frame, rounded shape, outline, bar, buttons and dim are drawn at the drawn rectangle by the same code; its newest buffer is scaled to the drawn client area (Smithay's `RescaleRenderElement` inside `MaskedSurface`, scale 1 when still; the mask's map comes from where the element is drawn). The title keeps its layout for the final width and is centred on the drawn bar, left out while it does not fit (no shaping per frame).
  - Not touched: layout, focus, configures, hit-testing (final rectangles), replays (the harness runs with motion off).
  - Setting: `effects.animations` (on/off, default on) in sash-wm's settings and the Settings app's Appearance page (golden updated, looked at).
  - Known limits: popups are placed by the final rectangle while their window moves; a window that resizes itself (not through the layout) jumps.
  - Tests: 6 unit tests in motion.rs (curve monotonic without overshoot, the duration, retargeting from the drawn rectangle, every jump case, the keyboard step, neighbours keeping their shared edge); 4 end to end in tests/motion.rs (a swap glides while the layout changes at once and frames stop at the end; a drag never glides and its snap at release starts where it was dropped; keyboard steps take 89 ms, the toggle ends motion at once, a resize configures the client before the window arrives; the same operations with motion on and off end in the same layout and focus); GPU (ignored without a GPU): `gpu_motion_draws_at_the_drawn_rectangle` (half way through a snap at scales 1, 1.5, 2: the old buffer scaled fills the drawn client area, the background shows outside; frames looked at), `gpu_motion_cost`.
  - **Measured** (release, headless NVIDIA, gaps 13/8, radius 13, every frame drawn whole and waited for; 54 frames per 233 ms motion at 240 Hz; three runs): 10 windows travelling at once (tile-all from a cascade and back) 5120x1440 p50 817-841 µs, p95 3427-3456 µs, p99 3721-3838 µs, max 4.5-4.8 ms; 3440x1440 p50 734-752, p95 3329-3357, p99 3376-3435 µs. Still frames of the same scene: p50 394-423 µs, p95 ~3.0 ms. The ~3 ms p95 is the same on the commit before this session (`gpu_rounded_cost_by_resolution`, before and after alternated twice: 10 tiles 5120x1440 p50 384-389 µs, p95 2956-3016 µs both), so it is this machine today, not the change (M18b measured p95 363-676 µs on the same GPU). The hardware log (debug build) had drag frames at p99 0.86 ms.
- **Animations, step 2: windows opening and closing** (owner: "continue", after step 1 ran on hardware). Built, pending approval:
  - Opening (motion.rs): a window seen for the first time (its first buffer) is drawn growing from 95% of its rectangle about the centre while it fades in, 233 ms, cubic-bezier(0.2, 0, 0, 1). The layout, focus and configures are final at once; its neighbours move by step 1's motion. Not at startup (the first frame), not fullscreen, not with the toggle off. A layout change during the opening moves it from where it is drawn; the fade carries on.
  - Closing (ghosts.rs): every frame keeps, for each window drawn, shared handles to its surfaces' GPU textures (textures that exist anyway; never read back, written or recorded), where they were, its decoration look and its title image. When a window leaves the layout (destroyed, client gone, unmapped) that entry becomes a ghost, drawn above the other windows (below the top layer and a fullscreen window) fading out with ease-in and shrinking to 95% about its centre over 144 ms, by the same mask, frame and decoration code as a live window; then it is dropped. At most 8 at once (the oldest goes). A window that was not drawn (behind a fullscreen window) or was fullscreen just goes. Ghosts belong to their GL context: a rebuilt renderer or a capture does not draw them. Toggle off: nothing kept, ghosts dropped.
  - The rounded mask element now also takes plain textures (`Content`: surfaces or textures); `Exact` (title and glyph images) and the decoration fills take an opacity; decorations are drawn from a `Drawing` (rectangle, frame, shape, look, title, opacity) so a ghost draws its bar as it last looked.
  - Tests: unit (opening grows from 95% and fades in, then stops; no opening at startup, fullscreen or off; opening and moving at once; the ease-in, the centre scaling, progress); end to end (a window opens drawn at 95% of its tile and transparent, then idle; closing changes the layout at once and the neighbour glides); GPU `gpu_closing_window_fades_out_from_its_last_frame` (after the toplevel is gone, half way through the fade the old window shows blended and shrunk at scales 1, 1.5 and 2, gone after 144 ms; with motion off gone at once; frames looked at). The opening fade on the GPU is covered by the alpha path the ghosts use, not by its own pixel test.
  - Measured: `gpu_motion_cost` with ghost keeping on and temporarily off, alternated twice: no difference beyond the run-to-run noise of this machine at the time (still p50 333-1077 µs, travelling p50 927-1374 µs in both; higher than step 1's runs in both, so the GPU was busier, not this change).
- **Fix (owner's hardware run, 2026-12-10): no Settings button in the launcher on a development run.** The shell showed the button only if /usr/bin/sash-settings existed, while sash-wm starts Settings from SASH_DEBUG_PROGRAM_DIR in debug builds, and the shell never saw that variable (the clean environment). Debug builds only: sash-wm passes SASH_DEBUG_PROGRAM_DIR on to the programs it starts, and the shell looks for sash-settings there. tools/check-release.sh now also proves the variable absent from the release sash-shell (with a debug-build control).
- **Drags under the dock** (owner, 2026-12-10, after the dock's first hardware run: "when you try to drag a window below where the dock is it just stops at the title bar and the cursor just continues"). Mouse drags: bottom bounded by the pointer (the layout keeps the top edge on the output), sides 55 px inside the output, top as before (`clamp_drag`). Other changes keep a window where a drag left it, never further out (`clamp_visible_keeping`); a usable-area change applies the strict rule (M13b). Recorded in CLAUDE.md under "Floating (M4)". Tests: `a_mouse_drag_goes_under_a_bottom_panel_and_nothing_else_pushes_it_further`; the property tests' invariant now allows a window a drag left past the usable area (inside the output); the panel property test lets such a window move back in.
- **Animations, step 3: focus and the snap preview.** Focus: each window's focus amount cross-fades over 144 ms (from where it is drawn when interrupted); the bar tone, glyph ink, opaque outline and the dim are mixed between the two looks (exact tokens at both ends); the title cross-fades from the image drawn before (kept from the last frame) to the new one. Snap preview: fades in over 89 ms, slides between zones in 89 ms, fades out when the pointer leaves the zones; gone at once when the drag ends (the window glides there). A kept title image made at another scale (an offscreen capture) is not drawn. Tests: unit (the cross-fade and its reversal; the preview's fade, slide, fade-out and cut; the mixed pieces), GPU `gpu_focus_cross_fade` (both bars between the tones at a quarter of the fade at scales 1, 1.5 and 2, the tokens at the end; frames looked at).
- **Animations, step 4: the launcher.** sash-wm marks a layer surface as the launcher when the shell (privileged) puts a dismiss grab on it. Opening: the first frame it is drawn starts it; it fades in, grows from 95% about its centre and rises 13 px from the dock's side (dock_position) over 144 ms; the shell draws it once. Closing: its textures from the last frame at rest fade out (ease-in) and sink 13 px towards the dock over 89 ms. Interactive at once (keyboard and hit-testing as before). sash-ui's tween: 144 ms on the design's curve (was 180 ms, ease-out cubic); its frame-count test updated (9 frames at 16 ms). Not built: cross-fades inside the launcher (page switch, Power row, search results) and the dock's indicator animations; each would redraw the shell on the CPU every frame (a full launcher draw is ~7 ms in release), to be measured first. Test: GPU `gpu_launcher_opens_and_closes` (transparent at first, lower and smaller at a quarter, exact at rest; half sunk and faded after the shell destroys it, gone after 89 ms; frames looked at).
- **Animations, step 5: minimize** (owner, 2026-12-12: "make the minimize animation"). sash_shell_v1 version 2 adds `set_icon_rect(identifier, surface, x, y, width, height)`: the shell reports each window's dock tile on its own layer surface (a window on screen: its app's tile, else its own; a minimized one: its own tile after the separator), again whenever a tile moves (a rebuild, a new dock size); a non-positive size forgets it; values beyond ±65536 (ICON_LIMIT), a surface that is not a layer surface of the shell, and unknown windows are refused without an error. Minimizing (the shell, the bar's button, the keybind): the layout changes at once; the window as last drawn (step 2's ghost) travels into its tile, scaled to fit it with its proportions kept, while it fades (ease-in on opacity), 233 ms; the tile's latest rectangle is used each frame (a minimized window gets a tile of its own a frame or two later). No tile: it fades out like a closing window. Restoring (the shell's activate, an activation token): it grows out of its tile (or from where a minimize still under way had got to) while it fades in, 233 ms. The toggle off: both jump. Tests: unit (fit and travel; a restore grows from its tile once, off keeps nothing); GPU `gpu_minimize_travels_into_the_dock_tile_and_restore_grows_out_of_it` (on and off: out of the layout at once, a quarter of the way smaller and nearer the tile and fading, ended after 233 ms; restored: back in the layout at once, drawn from the fitted tile, shown after 233 ms); `set_icon_rect_is_checked` (own layer surface only, forgetting, out-of-range and random values, the shell stays connected).
- **The dock: pins, reordering and menus** (owner, 2026-12-12: "pin apps, move apps around the dock, a good right click menu which works with multiple of the same app"; answers: pins in a shell file, not a setting; the menu lists windows plus actions; only design values already in docs/design.md; pinning from the launcher too).
  - Pins: desktop file ids in dock order, `$XDG_STATE_HOME/sash/pinned` (default `~/.local/state/sash/pinned`), mode 0600 in a 0700 directory, written through a temporary file and a rename (shared with Recent); no file: the fixed default list; an empty file: nothing pinned; invalid lines skipped; at most 34. A pinned app that is no longer installed is dropped at the next save (known limit). `Shell::new(apps, state_dir)`: tests pass None (they no longer read or write the user's recents).
  - Menus (sash-shell `menu.rs`): an xdg_popup on the dock's (or the launcher's) layer surface, placed by the compositor beside the tile (above a bottom dock, beside a side dock, 8 px away; it slides along the edge or flips to stay on the output), with an explicit grab (the keyboard while open: Tab, arrows, Enter, Escape; a press outside closes it and reaches nothing). An app's tile: its windows by title, those on screen under "Windows" and the minimized under "Minimized" (focused, then most recently focused first; at most 13 listed; an empty title shows "Untitled window"); New window (Open when it has none); Pin to dock or Unpin from dock; Move left and Move right (up and down on a side dock) for a pinned app; Close window or Close all N windows (asks each to close, as the bar's close; no confirmation, apps ask themselves). A window's own tile: its title, New window and Pin or Unpin of its app if known, Close window. The launcher's apps (grid and Recent): Open, Pin or Unpin; the launcher stays open. Look (no new design values; a menu section is still to be designed): sash-ui's flat buttons (34 high, 13 px, padding 13, hover 5%, pressed 8%), headers 13/600 secondary, hairline separators, the raised surface with a hairline edge, padding 8, radius by the spec's rule (≤ 21), width 144 to 377, titles cut with an ellipsis. Titles stay client text, never logged.
  - Reordering: a pinned tile pressed and dragged 8 px along the dock moves among the pinned tiles as the pointer passes them (live, saved at once; never animated: pointer-driven); its release activates nothing. Move left and Move right in the menu do the same by keyboard (the dock itself still has no keyboard focus: known limit, as before).
  - Every app tile moves (owner, 2026-12-12: "all apps can be moved in the dock as long as they're there, like on Windows on the taskbar"): pinned and running apps share one order (the dock's, in memory); a drag or Move left/right works on any app tile. A running app keeps its place while it has a window (minimized ones included: its tile goes while every window is minimized and comes back where it was); when its last window closes its place is forgotten and it comes back at the end. New apps (a new running app, a pin from the launcher) join at the end; pinning a running app keeps its place; the pins file saves the pinned apps in dock order (a move of an unpinned app saves nothing). Windows of no known app and minimized windows stay after the separator, in window order (not movable). Fixed on the way: a running app whose first window came after a window of no known app was drawn after the separator. Tests: `every_app_tile_moves_and_keeps_its_place_while_it_is_there`, `a_drag_takes_the_place_of_the_tile_under_the_pointer`, the unpinned case in the menu's unit test, and the harness test now drags the unpinned app in front of the terminal (nothing saved) and moves it back with its menu's Move right before pinning it.
  - sash-ui: `Pointer::Menu` (the right button's press; a left press in progress ends without activating), `Key::Menu` (the Menu key, Shift+F10), `UiEvent::Menu(node)`; popups (`Ctl::create_popup`, `PopupSpec`, `PopupSide`), dismissed popups arrive as `Event::Closed`; `Ctl::set_icon_rect` (sent only to a version 2 compositor).
  - sash-wm, popup grabs on layer surfaces (extends the M7 rule; for the owner): a grabbed popup whose root is a layer surface that does not hold the keyboard (the dock) gets the keyboard while keyboard focus stays where it was when the grab began; a change of focus (a keybind, a new window) or a press outside ends it. Before, such a grab ended at once (popup_done), because the grab needed its root to be the focused window. A press outside any grabbed chain (window or layer root) dismisses it and is not delivered. The launcher's dismiss grab treats a press inside its own popup chain (its menu) as its own.
  - Tests: sash-shell unit (rows of an app with focused, other and minimized windows; a side dock's wording; Open when not running; the launcher's rows; width limits and rounded corners; a click and Escape; pins parse, mode 0600 and 0700, missing versus empty); goldens `menu-dark-x1` and `menu-light-x1` (looked at); sash-ui `a_right_click_or_the_menu_key_asks_for_a_menu`; harness `the_dock_menu_pins_moves_and_handles_several_windows` (the real shell: each window's tile reported; a right-click lists both terminal windows; a row by keyboard focuses that window; the other app pinned from its menu and saved 0600; a drag reorders and activates nothing; Move left; a press outside dismisses and reaches no client; Escape; Close all asks both terminals and not the other app; a new shell reads the pins back) and `the_launcher_menu_unpins_an_app` (Menu key in the grid, Unpin, the launcher stays open). The existing dock test's centring check allows the odd pixel (the dock's width follows the clock's text; today's date gave an odd width).
- **Fix: app icons missing** (owner, 2026-12-12: "do so icons for all apps show up"). On the owner's machine 9 of 26 listed apps showed the stand-in icon. Cause of 4 (Blender, Dolphin, Cordial, tern): sash-ui kept at most 512 directories of an index.theme (MAX_DIRECTORIES, an E3 limit); the machine's hicolor lists 649 and its `scalable/*` come last, so SVG-only app icons were never found. MAX_DIRECTORIES is now 4096 (the 256 KiB index cap still bounds the work). Checked with a throwaway probe against the real lookup and loader (deleted after use): the four are found, drawn in colour, no fallback. Test: `a_large_theme_keeps_its_last_directories`; the cap test now checks exactly 4096. Still the stand-in, for the owner: Flatpak icons (/var/lib/flatpak/exports/share/icons) and per-user icons (~/.local/share/icons) are outside the approved roots (CLAUDE.md, E3 answers: known limit); an icon only in another installed theme (system-reboot in breeze; Adwaita is the theme, hicolor the fallback); an app with no icon file at all (hwloc).
- **Settings as an app** (owner, 2026-12-12: "the settings app is like an actual installed app that shows up in the app launcher and on the dock alongside normal apps"). When Settings is installed (the same check as the footer pill), sash-shell adds a built-in app entry, `sash-settings.desktop` (Name Settings; keywords Preferences, Configuration, Appearance, Wallpaper, Dock, Accent, Theme; never read from a file: a file with that id is replaced in place, since only sash-wm may start Settings, privileged). It is listed in All apps and search, goes to Recent, can be pinned and moved like any app, and its window (app id sash-settings) is an app tile on the dock instead of a window tile after the separator. Launching it (grid, search, Recent, dock tile, the footer pill) brings its window forward if it is open, else asks sash-wm to start it (start_settings; no activation token). Its icon is the chrome's gear (the footer pill's), on the same plate as the launcher tile. Its menus have no New window (one window). Not changed: the default pins (it is not pinned unless the user pins it), the footer pill. Tests: `settings_is_a_built_in_app` (unit), `settings_is_an_app_on_the_dock_and_in_the_launcher` (harness: an app tile, found by "wallp", Enter brings the open window forward without a token). The dock with Settings focused was drawn once and looked at (not kept).
- **Two test fixes (2026-12-12).** (1) `floating_windows_under_a_new_top_panel` found a case its expectation did not allow (saved in proptest-regressions): a window a mouse drag left 2 px above the top, then a 241 px top panel on a 600 px output, whose reservation is refused (the 640 x 360 cap), so the usable area does not change and the window rightly stays (the owner's rule of 2026-12-10: only a real change of the usable area moves it back). The test now expects exactly that when nothing was reserved; the code is unchanged. (2) The dock-menu harness test right-clicked while the compositor might still hold the previous menu's grab (the shell's destroy not yet processed): under full parallel load a press then only ended the old grab (the popup rule). Each right-click now waits until no grab is held; seen once in a release run, not reproduced in 12 full runs before the fix.
- **Rearranging the dock glides** (owner, 2026-12-12: "when you rearrange icons it's a bit more smooth and animated? right now it just snaps"). The held tile follows the pointer along the dock (its grab point kept; between the first and the last app tile), drawn above the others; the tiles that change place glide there from where they were drawn; let go (or the pointer leaving), it glides from where it is into its place; the menu's Move left and right glide too. 233 ms on the design's curve (docs/design.md, "Motion": things that travel). Only the drawing moves: order, saved pins, hit-testing and focus are final at once (Animations rule). Animations off (effects.animations): every tile at its place at once; the held tile still follows the pointer (direct manipulation, not an animation). sash-ui: `Tween` has a duration (`lasting`; default 144 ms), `anim::TRAVEL` (233, `theme::TRAVEL_MS`), `Ui::slide_from`, `Ui::lift`/`lifted`, `Ui::drawn_rect`; drawing uses the drawn rectangle and the held widget last; damage covers a moving tile with its indicator. For the owner: CLAUDE.md's Animations section says pointer-driven changes are never animated; the dock's gliding during a drag is the owner's request, and a "Superseded in part" paragraph in CLAUDE.md's Animations section (owner approved, 2026-12-12). Measured (618 x 97 dock, eight tiles, full draw, 200 draws): release p50 0.61 ms, p95 0.64 ms; debug (optimised dependencies) p50 1.82 ms; a frame redraws only the moving tiles' damage. A mid-drag frame was drawn and looked at (not kept). Tests: sash-ui `a_widget_slides_to_its_place_and_can_be_held`; sash-shell `rearranging_glides_and_the_held_tile_follows_the_pointer`.
- **Fix: kitty opened maximized over the tiles** (owner, 2026-12-12: "when you open kitty it takes the full screen space even though something else is on the screen, it overlaps it and doesn't tile"). Cause, found with real kitty 0.51.1 on the headless harness (a throwaway config and cache, `--config NONE`, only `sleep` shown, recorded PIDs killed): kitty saves its window state in ~/.cache/kitty/main.json and, when it last closed maximized, asks `set_maximized` again about 0.2 s after its first frame; sash-wm granted it (M5: a client's maximize is the top zone), so the window kept its tile but was drawn over every other tile. Not the cause: the owner's kitty.conf (colours and padding only), the default mode (tiled), floating. Decision (owner, asked twice: "ignore before the window appears" was approved first, then shown not to catch kitty): an app's own maximize request is ignored on a tiled window, and before a window first appears; it stays in its tile and gets a configure saying it is not maximized. mod+Up and the bar's button still maximize a tiled window; floating windows still obey their app; un-maximize and fullscreen requests are unchanged. Also fixed: a refused state request now always gets a configure in reply (xdg-shell; Smithay's send_pending_configure sent nothing when nothing changed), which also answers refused maximizes of fixed-size windows. Tests: `an_apps_maximize_is_ignored_on_a_tiled_window` (before the initial commit, before the first buffer, after the map as kitty does; the keybind still maximizes; checked to fail without the change), `client_maximize_on_a_tiled_and_a_floating_window` and `maximize_fills_the_usable_area_and_fullscreen_the_output` now maximize a tiled window with the keybind. Re-run with real kitty and a saved maximized state: both windows tiled side by side. The 61.8% cap on new floating windows (approved while floating was the suspected cause) was not built: it does not address this. CLAUDE.md's M5 decisions carry a "Superseded in part" paragraph for it (owner approved, 2026-12-12). Side effect of the investigation: the first probe ran kitty with the owner's real cache directory and overwrote the owner's remembered kitty window size and state (now 781 x 872, normal); kitty rewrites it when a kitty window closes.

### Panels from the mockups (owner, 2026-12-12)

The owner sent five mockups (08 launcher, 09 dock, 11 quick settings, 12 calendar, 13 Settings) and asked that the launcher, the dock, the dock's calendar and quick settings popovers and the Settings app match them; the other apps drawn in them (music, browser, calendar, files) are not built. Answers (AskUserQuestion): the mockups' glass with real blur built in sash-wm; quick settings drawn now, Dark mode, Keep awake and Do not disturb working, Wi-Fi, Bluetooth, volume, microphone and brightness unavailable until a D-Bus investigation is approved, no media card; the launcher shows recent files (recently-used.xbel); Settings gets everything in the mockup (new settings: the glass effect, blur strength, icon theme, interface font). The values are in docs/design.md ("PANELS"); CLAUDE.md "Panels from the mockups (owner, 2026-12-12)". The mockup files are not copied into the repository (the wallpaper's licence is unknown; the pages load fonts from the web).

- **Step 1, the spec**: docs/design.md "PANELS" (every value read from the mockups' markup), the dark on-accent text #0B1F1E (was #14181B), blue's dark value #6EA8FE (was #0A84FF). sash-theme: eight accent presets (teal, blue, purple, pink, amber, green, orange, graphite; light values only for teal and blue, the others use their dark value), and the tokens glass (#15191C at 82%; light #F3F5F7 at 82%, not drawn in the mockups), tertiary (white 45%; light: the secondary token), faint (white 38%; light: secondary), on-accent secondary (72%). Tests: `the_panel_tokens_are_the_spec`, and `contrast_of_the_panel_tokens_is_reported` (prints, does not fail). Under the thresholds, for the owner: dark tertiary text on raised 4.24 and on page 4.38 (4.5 needed; on chrome 4.52 passes); dark faint (week numbers) 3.44 to 3.56; light: blue text on its fill 4.02, and purple, pink, amber, green, orange, graphite as fills and as text backgrounds 1.57 to 2.72 (no light values given). The widget goldens were regenerated for the new on-accent colour.
- **Step 2, blur** (sash-wm/src/blur.rs, protocols/sash-blur-v1.xml): a privileged global `sash_blur_v1` (shell and Settings only, `can_view`), `set_region(surface, x, y, w, h, radius)`, one rounded rectangle per surface, kept in the surface's data (gone with it). While a frame's elements are built, each blurred surface (layer surfaces, their popups, the launcher while it fades in, decorated toplevels: the whole window shape, bar included) is followed by a blur slot; when the list is complete, slots are filled bottom first: what is below, inside the shape's bounds plus 2 sigma, is drawn into an output-sized scratch texture, then dual Kawase passes (down to a level chosen from sigma, then up), then a copy of the shape's part at half size with the 110% saturation; the result is drawn through the rounded mask (rounded.rs). Cached per surface: drawn again only when an element below in the area changes (id, commit, geometry, opacity), so a still desktop costs no pass. A glass window's bar is the glass tint (decorations `Look::glass`). Measured (gpu tests, release, this machine's GPU): the spread of a sharp edge is sigma 58 px for 55 (`gpu_blur_softens_what_is_behind_a_glass_window`, upright, no pass on a still frame); a full frame with ten windows and a launcher-sized glass window at 5120x1440: no blur p50 0.94 ms / p95 2.11 ms, blur kept 0.89 / 2.07, blur drawn every frame 1.45 / 2.88; at 3440x1440 0.77 / 2.04, 0.79 / 2.07, 1.40 / 2.82.
- **Step 3, the settings** (sash-wm/src/settings.rs): effects.glass (on), glass.blur (13, 21, 34, 55 or 89; default 55), icon_theme (a theme directory name under /usr/share/icons, checked as a name; empty: the system's, Adwaita) and font.size (13, 14 or 15; default 13). The stops and sizes are proposals (docs/design.md, "PANELS": the mockup shows only "55 px" with the knob at 55%, and "Manrope, 13 px"). font.size also sizes the window titles. sash-ui: `IconLoader::set_theme` and `installed_themes`, `tree::set_font_size` (every text style scales by size / 13).
- **Step 4, sash-ui widgets**: a toggle (44 x 25), a slider (stops, the arrow keys, Home and End), pressable containers (fill, radius, ring, checked), a picture under a container (the wallpaper thumbnails), the compact text field (34 high), the text field restyled to the spec (fill 8%, no outline), the bare launcher glyph (44 in 55), the minimized badge (no dot under a minimized window), captioned tiles 142 high with the icon 12 from the top. Tests: sash-ui/tests/panels.rs (goldens at scales 1, 1.5 and 2, dark and light). Tabler icons: 25 new (27 added, 2 unused ones dropped; 45 in all; plus added with the wallpaper gallery: 46), unmodified from the 3.50.0 npm package (its sha1 checked).
- **Step 5, the dock and its popovers** (sash-shell/src/dock.rs, popover.rs): the right zone (network and volume glyphs open quick settings, the clock opens the calendar; items 25 apart), the popovers 377 wide, glass, 8 above the dock zone, closed by a press outside or Escape. Quick settings: Dark mode, Keep awake (`/usr/bin/systemd-inhibit --what=idle ... /usr/bin/cat`, ended by closing its pipe) and Do not disturb (a state only: there are no notifications yet) work; Wi-Fi, Bluetooth, the microphone, volume and brightness are drawn as unavailable; All settings, Lock (unavailable), Power (Sleep, Restart, Power off, Log out; power off and restart ask). Calendar: the time, the long date, the ISO week and the city (TZ or /etc/localtime), the month with week numbers and the arrows, "No calendar connected", Open Calendar (the first installed app of the Calendar category), "Date and time settings" (unavailable). Goldens: sash-shell/tests/golden/{dock,quick-settings,calendar}-dark-x1.png.
- **Tests never read the user's data**: the shell reads the recent-files list and the account name only when main.rs gives them (`Shell::with_user`); tests and captures use fixtures (a made-up account, made-up paths).
- **Step 6, the launcher** (sash-shell/src/launcher.rs, recent_files.rs): 987 x 885; the search with the "Type to search" hint; Pinned and All apps over a 6 x 3 grid; "Recent files", 2 x 2 rows from `$XDG_DATA_HOME/recently-used.xbel` (read up to 4 MiB, at most 4096 bookmarks, scanned for `<bookmark>` without a general XML parser: no DTD, only the five XML entities and character references; local `file://` paths of files that still exist; names are client text, never logged), each opened with its default app (mimeapps.list [Default Applications] in the XDG config and data directories, else the first app whose MimeType lists it; text types fall back to text/plain); a row with no app is shown unavailable; the footer: the account (the passwd full name, else the login name, with initials), Lock (unavailable), Sleep and Power. The old Recent plate (recently launched apps), Clear, Files, Downloads and the Settings pill are gone from the launcher (Settings is an app in the grid); the recents file is still written by launches (nothing shows it now). On a shorter output the compositor configures the launcher shorter and the grid drops to two rows, then one (the VM's 1280 x 800 gives 669: one row); under 585 (an output under about 716 px high) it is cut (known limit; test `the_launcher_fits_a_short_output`).
- **Step 7, Settings** (sash-settings/src/app.rs): 1220 x 980, glass (the whole window blurred while the glass is on); the sidebar (the search, which filters pages by title and terms; the account card, which opens Users; the pages in three groups); the page card at most 780 wide. Appearance as in the mockup (theme cards drawn from the tokens over the stand-in wallpaper, eight swatches, the glass switch, the blur slider, the icon theme and interface font pickers, wallpaper thumbnails: the default and up to four found, decoded in Settings' process; since the gallery: the default, three and the Add tile). Desktop and dock: the dock position, new windows, focus follows the pointer, dim, animations. Keyboard and mouse: the layout search, repeat delay and rate, pointer speed, natural scrolling, tap to click, cursor size. About. Unavailable (no controls, the reason shown): Network, Bluetooth, Sound, Notifications, Users, Storage and Updates (D-Bus); Displays, Apps and Privacy and security (nothing to set yet). A picker row opens its choices below it. Tests: sash-settings/tests/look.rs (Appearance, Keyboard and mouse, Network; every page's controls have names) and sash-wm's end-to-end test (a click on the Light card sets the appearance in sash-wm).
- **Blur strength measured** (gpu tests, release): `gpu_blur_fit` prints the spread of a step for 3 to 7 levels and offsets 0.5 to 4: it follows the levels and offset up to about 55, then stays near 60 while the far plateaus collapse (a heavy tail). So 13 measures 15, 21 measures 21.5, 34 measures 35.5 and 55 measures 54.5 (within 25%), and 89 measures 62 with less contrast 89 px from the edge than 55 (121 against 154; `gpu_blur_follows_the_strength_setting`): stronger, but not a Gaussian of 89. Cost of a blur drawn every frame at 89: 5120x1440 p50 1.50 ms / p95 2.96 ms; 3440x1440 1.44 / 2.77 (55: 1.46 / 2.89 and 1.40 / 2.77).
- **Adding a wallpaper** (owner, 2026-12-12: JPEG approved with zune-jpeg; an Add tile with a gallery). sash-ui's wallpaper loader decodes JPEG through zune-jpeg 0.5.15 (MIT OR Apache-2.0 OR Zlib; MSRV 1.75; default features off, then std, x86 and neon, no `log`) and its zune-core 0.5.4: the two new crates in Cargo.lock, not in sash-wm's tree. Sides capped at 16384 like PNG, the file at 64 MiB; a JPEG missing only its end marker still decodes; every truncation of a real JPEG is tried and none panics (`a_jpeg_covers_the_target_and_bad_ones_are_errors`). sash-wm's wallpaper value accepts .png, .jpg, .jpeg and .svg in any case (it never opens the file). Settings scans ~/Pictures and ~/Downloads (newest first) then /usr/share/backgrounds and /usr/share/wallpapers (by path), three levels deep, links not followed, at most 96. The Appearance row shows the default, the chosen picture, the newest, and an Add tile; the gallery shows 20 a page (Previous, Next); choosing one sends it and returns to the page; Escape closes the gallery first. Thumbnails are decoded in Settings' process when drawn (release, this machine; a 4000 x 3000 JPEG): a smooth synthetic picture (651 KB) takes 16 ms at thumbnail size and 205 ms as a 5120 x 1440 wallpaper in the shell; pure noise at quality 92 (11.6 MB, worse than any photo) 83 ms and 272 ms. A page of twenty photos therefore blocks the window once for about 0.3 to 1.7 s (cached after). Worst case the cap allows: a 16384 x 16384 JPEG of 4.2 MB on disk decodes in 236 ms with a peak of 1.06 GB of memory (freed after), so a page of such files in ~/Downloads would take seconds; proposal for the owner: cap JPEG and PNG wallpapers at 64 megapixels (256 MB decoded) instead of 16384 per side. Release binaries: sash-shell +205 336 bytes (6 760 688 to 6 966 024), sash-settings +206 176 (6 310 000 to 6 516 176). Constants changed: Settings' wallpaper scan cap 48 to 96, the Appearance row 4 pictures to 3 plus Add. Keyboard: opening the gallery focuses its first picture, Next and Previous keep the focus on the button pressed (else the other one), Back and Escape return it to Add (`the_gallery_by_keyboard`). JPEG kinds tested: baseline, progressive, greyscale, every truncation. New Tabler glyph: plus (46 in all). Tests: `a_wallpaper_from_the_gallery`, `the_wallpaper_gallery` (goldens settings-gallery-dark-x1 and settings-appearance-picture-dark-x1, looked at), `an_empty_gallery`, `own_pictures_first_newest_first_then_the_systems`. Known limits: no file picker (pictures elsewhere must be copied into Pictures or Downloads); no EXIF rotation (a phone photo taken upright may show sideways); no progressive thumbnails.
- **Not built** (for the owner): shadows (the spec's window and panel shadows), the light glass, the D-Bus pages and quick settings controls (the investigation comes first), Lock, notifications for Do not disturb to silence.

### D-Bus investigation (owner, 2026-12-12; report only, no code)

Full report: docs/dbus-investigation.md. In short:
- **Library:** zbus 5.19 (64 crates, all MIT and/or Apache-2.0, about +2.3 MB stripped) is recommended, because AccessKit 0.24 uses it too (one D-Bus stack for the desktop and a screen reader). zbus 6.6 is lighter (28 crates, +1.6 MB) and dbus-rs much the lightest (3 crates, +79 KB, but it links the C libdbus).
- **Not D-Bus:** volume and the microphone go through PipeWire/WirePlumber; `/usr/bin/wpctl` is proposed (no new crate). Storage needs only `statvfs`.
- **Who connects:** sash-shell and sash-settings, each on a D-Bus thread feeding calloop; never sash-wm. System-bus names are trusted as their services; the session bus is not. SSIDs, device names and notification text are client text, never logged.
- **Smallest useful versions:** Wi-Fi (on/off, scan, connect, a new WPA2/3-Personal network saved for this user: no polkit prompt), Bluetooth (on/off, paired devices; pairing later, it needs an agent), brightness through logind (laptop panels only; this machine's monitor has none), and Sash as the notification server (its own investigation first).
- **Blocked without a polkit authentication agent** (not proposed): saving networks for all users, updates, the time zone.
- **Steps:** B1 (the plumbing, volume, brightness, Sound page), B2 (Wi-Fi), B3 (Bluetooth), B4 (notifications), then later items. Decisions for the owner: docs/dbus-investigation.md section 8.

### B1: volume, the microphone, brightness, the Sound page (2026-12-12)

The owner left the six decisions of docs/dbus-investigation.md to Claude: zbus 5.19, volume through wpctl, D-Bus only in sash-shell and sash-settings, the shared code in sash-shell's library (`system`), new Wi-Fi networks for the user only, B1 first (CLAUDE.md, "Wallpapers and D-Bus").

- **sash-ui**: `Ctl::waker()` gives a `Waker` (Send, Clone; a calloop channel inside, not in the API) whose `wake(tag)` arrives as `Event::Woken { tag }`. `Node::slider(..).level_bar(glyph)` draws the spec's level bar (34 high, radius 13, fill 8%, the accent to the level, the glyph 20 at 10); the whole bar is the track.
- **sash-shell `system`**: one thread ("sash-system") per process; requests merged (of the volume changes queued while one runs, only the last per device is made; a 51-step drag ran under 20 changes in the test), replies through a channel and a wake. `system::audio`: `/usr/bin/wpctl`, absolute path, no shell, only XDG_RUNTIME_DIR in its environment (sash-wm's spawner keeps it), only `get-volume`, `set-volume`, `set-mute` on `@DEFAULT_AUDIO_SINK@` and `@DEFAULT_AUDIO_SOURCE@`, output parsed strictly and capped at 256 bytes, killed (our child, by handle) after 2 s and reaped. `system::brightness`: the panel from /sys/class/backlight (type firmware, platform, raw; the entry checked as a name; files capped at 32 bytes), set through logind `Session.SetBrightness("backlight", name, value)` over zbus with a 2 s call timeout; the connection opens at the first change and only when a backlight exists (a desktop opens none); never below 5%.
- **Quick settings**: the Microphone tile mutes and unmutes; the volume bar sets the output in 5% steps (setting it unmutes; muted shows the muted glyph and the name "Volume (muted)"); the brightness bar where a panel exists. Levels from the system move the bars in place (a drag goes on); a level the user set wins over replies for 1 s. The output chevron (device list) stays unavailable: it would show device names.
- **Settings, Sound page**: output and input, each a volume slider (5% steps, the value beside it) and a mute switch; "Reading…" until the first reply; "No output device found" / "No microphone found"; without wpctl the reason. Opening the page reads the levels again.
- **zbus 5.19.0** (default features off; `async-io`, `blocking-api`; `p2p` in sash-shell's dev-dependencies only, for a stand-in logind over a socket pair): 36 new crates in Cargo.lock (3 of them Windows-only, never built here): async-broadcast, async-channel, async-executor, async-io, async-lock, async-process, async-recursion, async-signal, async-task, async-trait, blocking, endi, enumflags2, enumflags2_derive, event-listener, event-listener-strategy, futures-io, futures-lite, hex, memoffset, ordered-stream, parking, piper, serde_repr, signal-hook-registry, uds_windows, uuid, windows-link, windows-sys, zbus, zbus_macros, zbus_names, zcheapstr, zvariant, zvariant_derive, zvariant_utils. Licences from the workspace tree: 13 Apache-2.0 OR MIT, 15 MIT OR Apache-2.0, 10 MIT (cargo deny is not installed here). MSRV 1.87 (toolchain 1.99). An open connection adds 3 threads and no measurable CPU in 10 s idle (probe outside the repository). sash-wm: `cargo tree -p sash-wm -e features,normal,build` identical before and after; zbus appears only in its test build (through sash-shell, a dev-dependency); tools/check-deps.sh now fails if sash-shell, sash-settings, zbus or its runtime enters sash-wm's normal or build tree (with a control). Release binaries: sash-shell 6 966 024 to 10 216 680 bytes, sash-settings 6 516 176 to 7 436 800 (wpctl code, no D-Bus calls).
- **Tests**: wpctl output parsing (valid, muted, above 100%, twelve malformed); a stand-in wpctl script gets exactly the documented arguments and only XDG_RUNTIME_DIR; a hung one is killed within the timeout; a missing one gives nothing; the merged drag; no backend; the backlight fixture (types, a desktop with none, a zero maximum, oversized values, bad names); SetBrightness reaching a stand-in logind served over a socket pair; quick settings' bar and tile (keys, in-place updates, muted, unavailable); the Sound page (golden settings-sound-dark-x1, the controls, in place, the read on opening); goldens quick-settings-sound-{dark,light}-x1 (looked at). The machine's own audio was only read (`get-volume`, digits masked), never changed.
- **Not run**: brightness on real hardware (neither this machine nor the VM has a backlight); the VM end to end (installing pipewire and wireplumber in the guest needs the owner's approval, with the download size measured first); the trixie build.

### Launcher fix (2026-12-12)

The owner found that opening and closing the launcher from the keyboard four times made the fifth opening close at once, until the launcher was opened with the mouse. Cause, on both sides: sash-ui never destroyed a launcher's `sash_dismiss_grab_v1` when the launcher surface went away, and sash-wm pruned dead grabs only on a pointer press; after 4 (its `GRABS` limit) the next grab was refused, which sends `dismissed` at once. Fixed: sash-ui destroys a surface's grabs with it; sash-wm prunes dead grabs before applying the limit. Tests: `closed_launchers_do_not_use_up_dismiss_grabs` (a stand-in client that keeps its grab objects: fails at round 5 without the sash-wm half) and `the_launcher_opens_every_time_from_the_keyboard` (the real shell, mod+Space eight times: fails at round 5 without either half, and sash-wm holds a dead grab without the sash-ui half).

### B2: Wi-Fi (2026-12-12)

- **Backend** (`system::wifi`, NetworkManager over zbus, the system bus opened on first use): one read is `Properties.GetAll` on the manager, one `ObjectManager.GetManagedObjects` on /org/freedesktop (NetworkManager offers it; checked by introspecting interface names only) and `GetSettings` per saved connection (at most 64); the first call that gets no answer ends the read, so a hung NetworkManager costs one 2 s timeout, not one per object. Switching (`WirelessEnabled`), `RequestScan`, `Device.Disconnect`, joining: a saved network with `ActivateConnection`; a saved one with a new password through `Update` then `ActivateConnection`; a new one with `AddAndActivateConnection` and `connection.permissions = ["user:<login>:"]` (the form nm-settings-dbus(5) gives), the PSK kept by NetworkManager (`psk-flags` 0; `sae` when the access point offers only WPA3). Refused before anything is sent: 802.1X, WEP and OWE (known limit), a protected network never saved without a password, a password that is not 8 to 63 printable characters or 64 hex digits. A join is followed through its active connection's `State` every second for at most 45 s (then it is deactivated and given up); a new network whose join fails or is given up is deleted again (a wrong password is never kept and retried), and the password is asked for again; a saved, protected network that fails asks for its password too (it may have changed; the new one goes through `Update`). The login name comes from `USER` (kept by sash-wm's spawner), else `LOGNAME`, checked.
- **Thread**: Wi-Fi has its own thread ("sash-wifi"), so a slow NetworkManager never holds up volume or brightness. It sleeps unless asked; it reads every 3 s only while a Wi-Fi view is open (quick settings, or the Settings Network page, which also asks for one scan when it opens), and every 1 s during a join.
- **Privacy**: SSIDs are client text in the UI; `Ssid`, `Secret` and `Network` print no name or password (`Debug` hidden, tested); hardware addresses are never read; nothing is logged. The password field draws dots only (sash-ui's new masked text field, tested to match a field of dots and to stay out of the tree's and the semantics' output); a password typed is kept through a page rebuild and cleared when sent.
- **UI**: the quick settings Wi-Fi tile switches Wi-Fi and shows the network in use (the mockup's tile), followed while the popover is open; the Settings Network page (a proposal, docs/design.md) lists the networks, joins and disconnects. While the page shows, rows keep their places (new networks last) and a Connect button acts on its network by a number, never its row; the buttons are named "Connect to <network>" (client text).
- **Tests**: a stand-in NetworkManager served over a socket pair (zbus p2p; ObjectManager, properties and methods): the state from one read (one entry per name, the active one first, security from the flags), switching, scanning, disconnecting, all three join paths with their exact bodies, progress and the deletion of a failed new connection, the refusals, a dead NetworkManager answering in under a second; a hung one costing one call timeout (a 300 ms timeout: the read ends after 300 to 600 ms); cancelling a slow join; the worker following a connection that comes after Wi-Fi is switched on, never scanning unasked and reading nothing unwatched, and giving up a join at its limit; pure tests of the flags, the passphrase rule, the permission string and the device states; the quick settings tile; the Network page (golden settings-network-dark-x1, looked at; names and the unavailable states); joining (saved, new with a password kept through a poll, too short, wrong, cancel, disconnect, the switch); watching only on the page; rows staying in place through a poll that reorders and adds networks (the press joins the network shown); a saved network that fails asking for its password.
- **Sizes** (release): sash-shell 10 216 680 to 10 716 208 bytes; sash-settings 7 436 800 to 10 427 704 (it now links zbus for Wi-Fi). An open bus connection: 3 threads (measured in B1); the Wi-Fi thread is one more, asleep unless asked.
- **Not run**: against a real NetworkManager (the owner's machine was only introspected for interface names; nothing was switched or joined), and the VM (it needs network-manager and a virtual radio, mac80211_hwsim, in the guest: the owner's approval first, with sizes). Not built: wired connections, hidden networks, 802.1X, forgetting a saved network, a network list in quick settings (the tile has no chevron in the mockup).

### B3: Bluetooth (2026-12-12)

- **Backend** (`system::bluetooth`, BlueZ over zbus; BlueZ offers ObjectManager at `/`, checked by introspecting interface names only): one read is one `GetManagedObjects` (2 s timeout); the first adapter by path; its paired devices only (`Paired`), sorted by name (nameless last). `Adapter1.Powered` through `Properties.Set`; `PowerState` "off-blocked" is shown as turned off by a switch (the switch disabled). `Device1.Connect` and `Disconnect` on a second connection with a 30 s timeout (BlueZ answers when done), only for a device that is one of the adapter's paired devices at that moment.
- **Privacy**: device names are client text; a device without a `Name` is "Unnamed device" (its alias would be its hardware address, which is never read or shown); device object paths (which hold the address) live in `DeviceId`, whose `Debug` is hidden; `Device`, `BluetoothState`, `QuickBluetooth` print no name (tested). Buttons are named "Connect <name>" through the new `ClientText::prefixed` (sash-text; the result is client text, tested).
- **Thread**: its own ("sash-bluetooth"): a 30 s connect never holds up volume or Wi-Fi. It sleeps unless asked; it reads every 3 s while quick settings or the Bluetooth page is open.
- **UI**: the quick settings Bluetooth tile (the mockup's tile: the connected device's name); the Settings Bluetooth page (a proposal, docs/design.md): the switch (named "Bluetooth power", since the sidebar's page is "Bluetooth"), the paired devices with Connect or Disconnect, one at a time, a failure said; pairing is said to be not built. The services note on pages still waiting is reworded ("a system service that Sash does not use yet"); its golden moved to the Notifications page.
- **System module**: `System::start_with(Backends { audio, brightness, wifi, bluetooth }, wake)` replaces the per-backend constructors.
- **Tests**: a stand-in BlueZ over a socket pair (ObjectManager, Adapter1, Device1): the paired devices from one read (an unpaired one left out, a nameless one never shown by its address), power, connect and disconnect, refusing a device that is not paired or a made-up path, blocked, a dead BlueZ answering in under a second; the worker (answers, outcomes, watching); the tile; the page (golden settings-bluetooth-dark-x1, looked at), connecting (one at a time, a failure, disconnect, the switch), watching only on the page.
- **Not run**: against a real BlueZ (nothing on the owner's machine was switched or connected), the VM (bluez in the guest has no adapter; that path would show "neither answered"). Not built: pairing (an agent and a dialog), removing a paired device, battery levels.

### Launcher about 30% smaller (owner, 2026-12-12)

691 x 680 (was 987 x 885), every part on the ramp: padding 34 to 21, icons 89 to 55, cells 142 to 97 high (padding-top 8, `TILE_TOP` 12 to 8), the section gaps 21 and 34 to 13; the search field (55, 21 px text), the text sizes, the radius 34 and the footer unchanged. One grid row now needs 470 (was 585); the VM's 1280 x 800 shows two rows. docs/design.md records the new values beside the mockup's. Goldens re-blessed and looked at (launcher-dark-x1).

### B4: notifications, investigation (2026-12-12)

docs/notifications-investigation.md: Sash becomes the session's notification server in sash-shell (the session bus, a first; the .deb would depend on dbus-user-session), spec 1.3, no new crate; untrusted content capped (client text, no markup, icon names and checked image-data only, rate and count limits); banners at the top right, Do not disturb, the `ActivationToken` signal for focus. Eight decisions for the owner; nothing built.

### B4a: the notification server and banners (2026-12-12)

Built as accepted (CLAUDE.md, "Notifications"):

- sash-shell serves org.freedesktop.Notifications (spec 1.3) on the session bus
  (`notifications/server.rs`): GetCapabilities (body, actions, icon-static,
  persistence), Notify, CloseNotification (an error for an unknown id), GetServerInformation
  ("Sash", "1.3"), and the signals NotificationClosed, ActivationToken (before)
  ActionInvoked. The name is asked for with do-not-queue and no replacement; a
  name held by another program leaves Sash out (Status::Taken). Ids are never 0
  and never one still live. 13 shown per second per sender (64 senders followed;
  the rest answered, not shown).
- The model (`notifications/mod.rs`): text as client text, no markup, icons as
  theme names or checked image-data (8 bits, 3 or 4 channels, sides up to 1024,
  rows long enough; premultiplied), never paths or URIs; actions capped (3 slots,
  "Open" for the default action takes one; keys and labels of at most 64 bytes);
  5 s for expire -1, never for 0 or critical. The banners (`Center`): 3 shown,
  newest at the top, the rest wait; 89 kept (the oldest that is not showing is
  dropped with reason 1); an expired banner stays in the list (no signal;
  "persistence"); transient ones close at expiry; the pointer over a banner stops
  its time; Do not disturb shows critical only and resets at login.
- Banners (`notifications/banner.rs`, `shell/notify.rs`): one top-layer surface per
  banner (sash-ui has no input regions, so one surface for the stack would take
  presses in the gaps and blur them), moved with a new `Ctl::set_margins`. No
  surface while there is no banner. A banner never takes the keyboard (the list,
  B4b, is where the keyboard reaches notifications: known limit until then). No
  appear or go animation (sash-wm animates no layer surface).
- sash-text gained `TextStack::wrap` (a greedy wrap at spaces into at most N lines,
  the last cut with an ellipsis when drawn); sash-ui `Ui::wrap` uses it.
- Settings' Notifications page says who shows notifications (asked on the session
  bus when the page opens, on a thread: NameHasOwner first, so no server is ever
  started by D-Bus activation, then GetServerInformation) and where Do not disturb
  is. A switch for Do not disturb in Settings would need a new setting (it is shell
  state): not built, for the owner.
- Tests never reach the owner's session bus: in-process tests use
  `Notifications::for_tests` or a socket pair; the real-process shell test sets
  DBUS_SESSION_BUS_ADDRESS to a socket that does not exist. zbus 5.19 falls back
  to `$XDG_RUNTIME_DIR/bus` when the variable is unset (checked in its source,
  address/mod.rs), which is what a real session's shell uses (sash-wm's clean
  environment keeps XDG_RUNTIME_DIR only).
- After review (same day): signals go only to the sender's unique name (an
  activation token broadcast to the bus would let any program take focus); the
  session connection and the name request run on the "sash-notify" thread
  (Status::Starting until then); image-data is kept at most 89 x 89 (89 kept
  notes then hold at most about 2.8 MB of pictures, not 356 MiB); a pressed
  action whose token has not come within 1 s is sent without one.
- Tested on a real bus: a private dbus-daemon per test (its own socket in a
  scratch directory, no service directories, killed by its pid): the name taken,
  a second server refused (Taken), Settings' check telling Sash, another
  program and nobody apart, and a signal reaching the sender but not another
  connection listening for the interface's signals.
- Known limits: the rate table follows 64 senders; one evicted and heard again
  starts a fresh count (a sender that reconnects gets a new unique name anyway).
  "persistence" is advertised, but until B4b an expired banner is kept with no
  way to see or dismiss it. Focus on a click is not verified with a real app
  (the test proves a non-empty token is signalled). The token fallback has no
  test (the compositor always answers).
- Open, for the owner: a nested sash-wm run on a host without a notification
  server makes the nested shell the host session's server while it runs. The
  VM guest did not install dbus-user-session.
- Owner, after B4a: the CLAUDE.md section and the as-built differences are
  confirmed; the guest gets dbus-user-session and libnotify-bin (guest-setup.sh
  for new guests; tools/vm/desktop.py installs them by apt in an existing one).
  desktop.py step 5: GetServerInformation on the session's bus answers "Sash",
  and notify-send (made-up text) maps a notification layer surface.
- VM run (2026-12-13, release builds from the trixie container, a fresh guest):
  7 of 9, three runs alike. Both notification checks pass; the screendump shows
  the banner at the top right ("Mail", the time, "Alex Doe", "Lunch at noon?",
  the close button). The two failures are the Settings steps and predate B4a:
  apps started from the launcher by keyboard map unfocused. The log shows foot
  "activation granted" and 19 ms later "mapped unfocused: keyboard input just
  now", Settings the same: the typing guard (M19a) counts the keys typed into the
  launcher (a layer surface of the shell, a client) and wins over the shell's
  token at map, so Tab, Tab, Tab, Enter went to foot. Open, for the owner (see
  the report): the rules say token-started windows take focus (window manager
  requirements) and that only a spawn keybind exempts a window from the guard
  (M19a). desktop.py now prints the guard's log lines after starting Settings.
- Not run: the VM (busctl Notify in the guest), any real app (notify-send needs
  libnotify-bin in the guest: the owner's approval first).

### Launcher a little larger again (owner, 2026-12-13)

At 691 wide it matched a dock with about five apps (567 with three, 63 more per
app), which looked odd. Now 843 x 712: about 85% of the mockup's 987, the
section gaps back to the mockup's 21; the parts inside unchanged (icons 55,
cells 97, the search 55 high). One grid row needs 502, two 607; the VM's 669
holds two.

### Launches and the typing guard (owner, 2026-12-13)

Found by the VM run after B4a: Settings, started from the launcher by keyboard,
mapped unfocused, so the keys meant for it went to foot. The keys typed into the
launcher count as typing, and the release of the Enter that started it (after
the spawn) cancelled the spawn's exemption. Owner's decision: a window started
with the shell's token takes focus whatever was typed; windows without one keep
the guard.

- A shell token granted before the window maps already gave it focus, which the
  map keeps (a test now pins it down:
  a_window_the_shell_launched_takes_focus_past_the_typing_guard). The log said
  "mapped unfocused" for it anyway; it now says so only when the window really
  maps unfocused.
- A key release is no longer typing (seat.rs; test
  a_key_release_after_a_spawn_keeps_the_exemption, which fails without the fix).
- start_settings counts as a spawn (focus.note_spawn), like a spawning keybind.
  No harness test (it would need a process-wide SASH_DEBUG_PROGRAM_DIR); the VM's
  desktop scenario checks it.
- VM (2026-12-13, release builds from the trixie container): desktop.py 9 of 9,
  no window mapped unfocused; Settings took the keyboard and chose Light; foot
  got no stray Enter (screendumps looked at).

### B4b: the notification list (owner, 2026-12-13)

Built as proposed in docs/notifications-investigation.md (decision 2a): a section
of the calendar popover, in the agenda card's place (the agenda only said that no
calendar is connected; it returns when a calendar source exists). Values in
docs/design.md (the B4b proposals).

- Every notification the shell holds, newest first: banners showing, waiting,
  and kept (expired, or hidden by Do not disturb); 89 at most (B4a's cap).
  Transient ones are never kept (B4a).
- Each row: the app's icon, the summary, one line of the body, the time, a close
  button (NotificationClosed reason 2; a banner still showing goes with it).
  "Clear all" dismisses every one (reason 2 each). The list has no actions and no
  "Open": as proposed, it shows and dismisses (the banner's buttons act).
- 3 to a page (sash-ui has no scrolling list), Previous and Next as in Settings'
  gallery. The card is one focus group: Tab reaches it, the arrow keys move
  inside, so the banners' content is reachable by keyboard here.
- The list follows the center while the calendar is open: Center::revision
  changes when a note is added, replaced or removed, not when a banner's time
  runs or stops (no rebuild per pointer motion over a banner).
- Tests: the popover's list (empty, paging, the page back in range, names,
  Dismiss and Clear all); quick settings ignores a list; the center's list
  order, Clear all and revision; end to end in sash-wm's harness (two
  notifications, the clock opens the calendar, Tab and Down reach a close
  button, the app hears reason 2, the banner goes, Clear all empties it);
  goldens calendar-notifications dark and light, calendar-dark-x1 re-blessed
  (the empty list in the agenda's place). Looked at.
- Known limits: the calendar popover is taller with a full page (714 at x1);
  on a screen under about 850 logical pixels high it no longer fits above the
  dock (no scrolling). Client text has no plain text to compare in tests, so
  rows are told apart by their times.

### The tray: investigation (2026-12-13)

The owner asked for the dock's tray as in the mockup 09. CLAUDE.md asks for a trust
investigation first: docs/tray-investigation.md. Nothing is built.

- The mockup: a capsule 34 high, radius 13, fill 8%, padding 0 8, gap 8 (already in
  docs/design.md), holding an up-chevron 13 px and three app icons at 21 (116 wide).
- The protocol: StatusNotifierItem over the session bus (sash-shell would be both
  the watcher and the host), menus through com.canonical.dbusmenu. No new crate.
- Trust: any session program can register an item; nothing in the protocol says who
  an item belongs to. Proposed: caps on items, sizes and rates, client text
  everywhere, calls with a timeout on the D-Bus thread, focus only through a token.
- Steps T1 (watcher, host, capsule, clicks, chevron) and T2 (menus), a report and a
  STOP after each. Nine decisions for the owner (section 9 of the investigation).

### Tray T1 (2026-12-13)

The owner's answers to docs/tray-investigation.md, section 9: build it with the caps;
the chevron only when there are more than 3 icons (option b); Passive items hidden
in the capsule and listed under the chevron; the token first through
ProvideXdgActivationToken, else the window opens unfocused; menus in the existing
menu style with a Back row (T2); the VM guest gets python3-gi and
gir1.2-ayatanaappindicator3-0.1. Built as proposed, not answered on their own:
both watcher names, the limits, IconThemePath ignored. The decisions are meant for
CLAUDE.md ("The tray"); that edit waits for the owner.

Built:

- sash-shell/src/tray/: the model (Status, Item, the pixmap check: the first 8
  entries, sides 1 to 1024, length exact; the smallest at least 42 wide, else the
  largest; ARGB in network order to premultiplied RGBA, kept at most 89; theme
  names never paths) and the capsule's split (up to 3 items that are not Passive;
  the rest under the chevron).
- tray/watcher.rs: org.kde.StatusNotifierWatcher and
  org.freedesktop.StatusNotifierWatcher served in the builder (no call before the
  interface is there), each name asked for with DoNotQueue (never replacing another
  owner). An item registers by bus name or by object path (then it is the caller's
  own connection); a name that is not the caller's own must be owned by the caller,
  so a program cannot register another program's items. Caps: 3 items per
  connection, 34 in all (over them: refused and counted). Each item has its own
  thread (a hanging app stalls only itself; calls time out after 2 s): it reads
  every property (the KDE interface, else the freedesktop one), follows the item's
  signals with at most 13 re-reads a second (changes merged; clicks still made at
  once), calls ProvideXdgActivationToken then Activate, and goes when its
  connection or name goes (NameOwnerChanged). Registered and Unregistered signals
  are sent on both interfaces. Nothing an item sends is logged.
- The shell (shell/tray.rs): only main.rs connects to the session bus; a re-read
  that changes nothing shown is dropped (apps resend the same icon often); a new
  item set rebuilds the dock, a new picture only swaps it. A click asks sash-wm for
  a token (1 s at most, then without one), then the item is activated with it.
  The chevron opens the existing menu style with one row per item not in the
  capsule (its title, else its id, else "Tray item"); a row activates it the same
  way. Accessible names: the item's title (client text); the chevron "Tray: more
  items"; the capsule is one keyboard group.
- The dock: the capsule first in the right zone, 17 past the last tile's gap and 25
  from the network glyph (mockup 09); vertical on a left or right dock with the
  chevron pointing away from the edge. sash-ui gets Tabler's chevron-up (MIT, the
  set already in NOTICE).

Not in T1 (to report):

- Middle click (SecondaryActivate) and the wheel (Scroll): sash-ui's pointer has
  no middle button and its wheel event is not tied to a widget. Left out rather
  than built half.
- Right click does nothing until T2 (menus); an ItemIsMenu item is activated like
  the others until then.
- NeedsAttention with no attention icon: the item's own icon, no mark. The dock
  has no needs-attention mark yet (windows neither); it needs a design value.
- Tooltips, overlay icons, AttentionMovieName: not used (as proposed).
- AppIndicator items (libayatana-appindicator, what most apps use) have no
  Activate method (checked in the VM: "No such method"): until T2 a left click on
  them does nothing; their menu is the way in.
- Trixie's Adwaita ships only symbolic status icons: an item asking for
  "dialog-information" finds only dialog-information-symbolic and shows the
  fallback glyph (seen in the VM). Trying the -symbolic name as a fallback is a
  proposal, not built. Ignoring IconThemePath means an app that ships its own icon
  files and sends no pixmap shows the fallback glyph too.
- The pixmap caps apply after the whole D-Bus reply is read (zbus reads it first;
  the bus's own message size limit bounds it).
- The chevron's list has no row cap (at most 31 rows with the caps).
- Test gaps: goldens only for three items with the chevron at x1, dark and light
  (the investigation listed one, three and more, at two scales); a theme-named
  tray icon is not drawn by any test (pictures and the fallback only); the side
  docks are checked by rectangles (a column, 8 apart, centred), not by goldens.

Tests: the model (split, pixmap checks, names never paths, the attention icon); the
watcher on a private dbus-daemon (by name: read, NewStatus followed, the token then
Activate, gone with its connection; a second watcher gets Taken; by path; the cap
of 3; another program's unique name and well-known name refused, checked with a
mutation: without the check the test fails); end to end in sash-wm's harness (one
item and no chevron; a click activates it with sash-wm's token; five items with one
Passive: three in the capsule, the chevron, its list holds the Passive one and the
fifth, a row activates with a token; back to three: no chevron; none: no capsule);
goldens dock-tray dark and light (looked at); the capsule on a side dock is a column; the VM scenario (desktop.py, 14 of 14: a Gio item by bus name shows in the capsule, a click gives it a 32-byte token then Activate; an AppIndicator registers by object path; the shell keeps running); the contact sheets re-blessed for the
new glyph (looked at).

### Tray T2, menus (2026-12-13)

The owner confirmed after T1: the chevron also when only Passive items are left out,
both watcher names, the limits, IconThemePath never read (CLAUDE.md, "The tray").

Built:

- tray/menu.rs: a GetLayout reply read into entries: labels as client text without
  the access-key marks ("_" goes, "__" is "_"), separators, enabled, check and radio
  states, submenus; invisible entries left out; at most 144 entries in all and 3
  levels (a deeper submenu shows as an empty submenu row). Shortcuts and icons are
  not kept (the dock's menu style has neither).
- The watcher: an item's thread reads its menu (AboutToShow(0), then GetLayout of
  the whole tree with only the properties used), sends a chosen entry's "clicked"
  Event after ProvideXdgActivationToken with the click's token, reports an Activate
  that the item does not have (UnknownMethod: libayatana's items) and follows the
  menu's LayoutUpdated and ItemsPropertiesUpdated (merged with the 13 a second
  rule).
- The shell: a right click or the Menu key on an item, a left click on an item that
  is a menu (ItemIsMenu) or has no Activate, and a row of the chevron's list for
  such an item, ask for its menu; it opens over the item's icon (over the chevron
  for an item under it) in the dock's menu style when the app answers (an empty
  menu opens nothing). A submenu row replaces the rows with its own, Back first; a
  menu that changes while open is read again and its rows replaced, the submenu kept
  if it is still there. A chosen entry asks sash-wm for a token (1 s at most), then
  the app gets it and "clicked". The menu goes when its item goes.
- Rows: the check glyph before a chosen check or radio entry, a chevron-right
  before a submenu entry, Back with chevron-left (docs/design.md, PROPOSAL); disabled
  entries are drawn disabled; no separator first, last or twice.

Not in T2: icons in menu rows (dbusmenu icon-name and icon-data), shortcuts, and
"hovered" events; an unchosen check or radio entry shows no glyph (no empty box);
the accessible state of a chosen entry is its glyph's name ("Selected"), not a
checked state (sash-ui's buttons have none). Middle click and the wheel, and the
attention mark, are still not built (T1's list).

Tests: the layout reader (labels, separators, checks, disabled, invisible left out,
the third level kept and a fourth not, the 144 cap); the watcher on a private bus
(AboutToShow before GetLayout, the token before "clicked", LayoutUpdated reported,
an item with no Activate reported); end to end in sash-wm's harness (a right click
asks for the menu, the rows, into a submenu and Back, an entry chosen with
sash-wm's token, the menu after an Activate that is not there, a menu item's left
click asks for its menu and never activates); goldens tray-menu and tray-submenu
(dark, looked at); the VM scenario, 15 of 15 (a real AppIndicator: a left click
opens its menu above the dock at the tiles' menu height, "_Example" shown as
"Example", Tab and Enter choose it and the app's GTK handler runs).
- Tray menus open over the item at the height of the tiles' menus (an icon is 21,
  a tile 55: the first VM run showed the menu over the dock).


### Files (owner, 2026-12-13)

The owner sent the mockup 15 (grid and list) and asked for the file manager.
docs/files-investigation.md has the investigation and the answers; CLAUDE.md "Files".
Started by sash-wm with a read-only role (settings to read, blur), Sash's bar on top,
tokens from the focused client for files it opens, UDisks2 for drives (F3), a 0600 state
file for its view choices, the shared .desktop and launch code moved into sash-ui.
Steps: F1 browsing, F2 file operations, F3 tabs and drives; a report and a STOP after
each.

- **F1, browsing (built; pushed as fac2929).**
  - sash-wm: `Role::Files` (trust.rs) sees sash_settings_v1 and sash_blur_v1 only
    (`first_party` replaces `shell_or_settings`; `Set` is refused unless the role is
    Settings); `/usr/bin/sash-files` on the fixed list (`Program::Files`);
    sash_shell_v1 version 3 adds `start_files` (no arguments; one instance, as
    Settings). Tests: `files_reads_the_settings_and_blurs_and_nothing_more`,
    `start_files_starts_nothing_when_files_is_missing_or_running`,
    `a_file_opened_with_enter_from_files_takes_focus` (the focused-client token, before
    and after the map), the real-process
    `files_started_for_real_reads_settings_and_its_apps_get_nothing`; each
    mutation-checked.
  - sash-ui: .desktop parsing, the default-app rules, launching, recent files and the
    clock moved from sash-shell (re-exported there); a built-in Files entry like
    Settings; popups on windows (the sort menu); `Input::Modifiers`, `Input::Shortcut`
    (Ctrl plus a letter or digit: never text, so Ctrl+digit no longer types a digit
    into a field), Page Up and Page Down; `Ui::focus_quietly`; `IconLoader::has_named`.
    13 Tabler glyphs (60 in all), unmodified from the 3.50.0 npm package (sha1 checked).
  - sash-shell: Files in the launcher and dock when /usr/bin/sash-files exists, started
    through `start_files` (an open window is activated instead); no "New window" for
    built-ins.
  - sash-files (new crate, nix 0.31 with "fs" for statvfs, approved): the toolbar
    (back, forward, path crumbs or the search field, search, list, grid, Compact,
    details, Sort menu), the sidebar (favourites from user-dirs.dirs, Recent, the root
    drive with its usage, Trash), the grid with thumbnails (PNG, JPEG, SVG on a worker
    thread, never written to disk) and the list with a sortable header, the details
    pane, the status bar; folders first, natural order; keyboard, Shift and Ctrl
    selection, double-click 400 ms; files opened with their default app and a token
    asked with the click or key that opened them; the view choices (never names) in
    `$XDG_STATE_HOME/sash/files`, mode 0600. Listing and folder counts on an I/O thread
    (the newest request wins). Only the visible lines become widgets: 100 000 entries
    sort and build in 46 ms with 147 widgets (debug test build, this machine).
  - Tests: sash-files unit tests (17) and tests/window.rs (9): goldens of the grid and
    the list, dark and light, scales 1, 1.5 and 2 (made-up home, icon theme and MIME
    database; looked at), every control named, keyboard, clicks and double-click,
    search, the remembered view (0600, no names), hostile names (invalid UTF-8, control
    characters, bidi overrides, Arabic, 247 bytes, combining marks) never in debug
    output, a huge folder, an unreadable folder.
  - Known limits: paths that are not UTF-8 are shown but cannot be opened (the launch
    code takes text); no folder watching (the place is read again when the window gets
    the keyboard); folder item counts only for the first 1000 folders, capped at 9999;
    the details pane's menu button is left out; no file operations (F2), tabs or other
    drives (F3).
  - Checks (F1): tools/check-all.sh passes (788 / 780 / 818 tests passed in the three
    configurations, 5 font goldens skipped, cargo deny ok, release check ok, trixie
    glibc floor GLIBC_2.39); similarity skipped (no pinned reference on this machine).
    VM: the desktop scenario 15 of 15 (Files installed root 755, /usr/share/mime/globs2
    present); the DRM scenario 37 of 38 on the first run and 38 of 38 on the second. The
    failure, "flips that stop trip the watchdog" (SASH_DEBUG_STOP_FLIPS=20), saw sash-wm
    exit with no watchdog line: a flaky VM check, not touched by F1 (no renderer or DRM
    change); recorded here, not fixed. cargo deny warns that deny.toml's ignore of
    RUSTSEC-2026-0196 no longer matches any crate (an older line, for the owner).
- **F2, file operations (built, waiting for the owner).**
  - sash-files `ops` (pure std plus nix's renameat2, no UI): new folder, rename,
    copy, move, trash, restore, delete for good, empty Trash, undo. Nothing is ever
    overwritten (files created with O_EXCL, renames with RENAME_NOREPLACE, a hard
    link where the file system lacks it); links are copied and removed as links,
    never followed; a folder never goes into itself; a move across file systems is a
    copy, then the source removed; a cancelled copy removes only what it made; a
    taken name gets the next free one ("a 2.txt", "a.tar 2.gz", ".bashrc 2"). Errors
    carry a kind only, never a path.
  - The freedesktop Trash spec: `$XDG_DATA_HOME/Trash` for the home's file system;
    on another one `$top/.Trash/$uid` when `$top/.Trash` is a sticky folder that is
    not a link, else `$top/.Trash-$uid` (made 0700); the .trashinfo is written first
    (O_EXCL, the free name), then the file moved; Path percent-encoded (absolute in
    the home Trash, relative to the top on other drives), DeletionDate in local
    time. Reading a .trashinfo refuses "..", an empty Path and files over 64 KiB.
  - Operations run on a "files-ops" thread with progress every 100 ms and a cancel
    flag; the window never waits on the disk.
  - The window (docs/design.md "File operations"): the item, background and folder
    menus, the rename field, the message row (Undo; progress with Cancel; the one
    confirmation; errors), the keys, undo (34 kept).
  - sash-ui, the clipboard and drag and drop on the client side (app/transfer.rs,
    wl_data_device_manager version 3, no Wayland type in the API): `Ctl::set_clipboard`
    (with the latest key or press serial), `Ctl::paste` -> `Event::Pasted`,
    `Ctl::start_drag` (the held press's serial), `Ctl::accept_drops`,
    `Event::DragOver` answered with `Ctl::drop_action`, `Event::Dropped`,
    `Event::DragLeft`, `Event::DragEnded`, `Ctl::clear_clipboard` (destroys the app's
    own source if it is still the selection). What arrives is read on a thread through
    a socket pair with one 5 s deadline for the whole read and a 4 MiB cap, as `Received` (its Debug shows
    the type and length only); what the app offers is written on threads, at most 8 at
    once (past that the request's pipe is closed). Offers keep 32 MIME types of at most
    256 bytes, as sash-wm.
  - sash-files `uri`: text/uri-list and x-special/gnome-copied-files, both ways;
    parsing takes local file:// URIs only (no other host, no "." or ".." segment, no
    NUL, no query or fragment), at most 10 000.
  - The clipboard and the Trash: with a window, a paste reads the session's clipboard
    only (Files' own copy is not used when someone has copied something else since);
    a cut is pasted once (it leaves Files' clipboard and the session's at once);
    nothing inside the Trash is pasted, dropped or dragged out (only Restore takes it
    out, so no .trashinfo is left behind); a drop on the Trash trashes only as a move.
    A plain press on one of several selected items keeps them all until the release
    (a drag carries them all). Every Debug output of the operations' types shows
    kinds and counts, never paths (`Transfer` and `Received` too).
  - sash-wm: sash-files as a dev-dependency (tests only, like sash-settings).
    tools/check-deps.sh passes (no sash-files in the normal or build tree), and
    `cargo tree -p sash-wm -e features,normal,build` is identical with and without it
    (674 lines).
  - Tests: sash-files unit tests (36: ops 16, uri 4, the F1 ones), tests/operations.rs
    (16: each operation with its undo, the confirmation, errors with no names, paste
    from another file manager, drops on items, sidebar places and the background,
    refused drops onto the source folder and onto itself, every control and menu
    named, three goldens looked at, a cut pasted once, the Trash's contents leaving
    only by Restore, several selected items kept for a drag, Ctrl and Shift at a drop,
    no name in any Debug output), tests/window.rs (9; its goldens regenerated for the
    details pane's menu button), sash-wm tests/files_app.rs (4, the real Files on its
    privileged connection: Ctrl+C read by another client in both formats; a drag from
    another client copied into the folder; a drag from Files read by another client as
    a uri-list; a cut pasted in Files leaves the clipboard empty for the other client).
    Mutation checks, each restored: plain rename (3 ops tests fail), copying through
    links, removing through links, no selection set, no answer to a drag, no drag
    started, no Trash filter, the selection collapsed at the press, a Job's Debug
    showing paths, the session clipboard not cleared (each fails its test).
  - As fixed (owner's report, 2026-12-15: "pressing a file and moving the pointer
    shows nothing; no drag happens"): in sash-wm's test harness with the real Files
    the drag did start (past 8 px of motion, with the press's serial; a press, small
    motions across the window and a release on a folder moved the file into it; the
    same tiled, floating, in the list view and with no pause after the pointer came
    in). The stage-C logs hold no "start_drag refused", but an accepted drag logs
    nothing either, so they cannot tell "accepted" from "never asked for"; not
    reproduced: a drag that never starts. What was certainly missing was anything to
    see (and a drop back into the folder the file came from is refused by design, so
    press, move and release there did nothing visible at all): no drag icon, so nothing followed the pointer. sash-ui's
    `Ctl::start_drag` now takes a `DragIcon` (pixels drawn by sash-ui, a buffer
    scale, a hotspot): a wl_surface given to start_drag, its buffer attached after
    it, the hotspot set once with wl_surface.offset (attach x, y before version 5),
    destroyed when the drag ends (cancelled or finished) or when the next drag
    starts (a refused drag tells nothing back). Files draws it as docs/design.md
    "FILES" says (the item's grid picture, the count badge for two or more). Tests:
    sash-wm tests/files_app.rs `a_file_dragged_onto_a_folder_in_files_moves_into_it`
    (small motions, no drag under 8 px, the icon has the dnd_icon role and a 72 x 72
    buffer with the pointer on the spot pressed, the folder drawn chosen, moved, the
    icon gone), `two_files_dragged_from_files_carry_one_picture` (both paths in
    another client's uri-list, the icon gone at the drop before the target reads)
    and `a_drag_refused_for_a_late_start_leaves_nothing_behind` (press, motions and
    release before Files reads them: no drag, no icon, the next drag works); sash-files tests/window.rs `the_drag_picture` (four goldens,
    one and three items at scales 1 and 2, looked at; the hotspot; the badge only for
    two or more; a press off the picture, on the name or a list row's text, puts the
    pointer on the picture's middle). Not verified on hardware yet.
  - Known limits: Ctrl and Shift at a drop count only while Files has
    the keyboard (modifiers go to the focused client), so a drag from another app
    uses the default (copy), and a drop's action is worked out again on motion only
    (Ctrl pressed over a still pointer counts from the next motion); in the Trash the details pane shows the Trash location,
    not the original; delete for good has no undo; a rename typed as text cannot make
    a name that is not UTF-8; the Trash on other drives is tested through
    `volume_trash` directly (no second file system in the tests); no folder watching
    (the folder is read again after each operation and when the window gets the
    keyboard); a paste or drop over 4 MiB of URIs (about 40 000 paths) is refused.
- **Settings: the focus ring after clicks (owner's report, 2026-12-13).** After a click
  on a theme card or a picker row ("drop-down"), the page built again showed the
  keyboard's focus ring around it: around a card it cut through the radio and the text
  below, around a picker row it covered the top of the open choices. Two causes: the
  rebuild restored focus with `set_focus` (always the ring), and the ring took the
  generic radius (21) instead of the widget's own (13 for the cards). `Ui::refocus` puts
  focus back keeping the ring as it was (Settings, the launcher and the quick settings
  and calendar popovers use it after a rebuild; Files already kept it); the ring follows
  a container's own radius. Tests: a click on a card and a picker row shows no ring and
  Tab does; the ring around a card leaves its radio's pixels alone (24 changed with the
  generic radius); the same click test in quick settings. Choosing in a picker was found
  working (the value is sent and the row closes); nothing else wrong was seen there.
  Second report (the outline still wrong): two more causes. The pointer rests on the
  card after the click, and the card's hover box (5% fill and hairline) wrapped the
  preview and the label together, its corner through the radio; and a container's
  outline was drawn under its children, so the small window in the preview hid the
  bottom of the selected card's accent ring. Now a container's outline is drawn after
  its children, and `Node::shows_state` lets a part of a pressable (the theme card's
  preview) show its hover, press and focus ring, so the label gets no box. Tests: the
  hover and the keyboard ring leave the radio's pixels alone (238 changed before);
  the three Appearance goldens updated (786 pixels each, the cards' bottom edges).
- **sash-ui speed, step 1: one layout per change (owner, 2026-12-13).** Adding,
  removing or changing a widget laid the whole window out again and scanned it for
  accessible names, so a page of N widgets was laid out N times. `Ui::begin_batch` and
  `end_batch` defer both to the end of the batch (nested batches end with the last);
  a focus change inside a batch moves the ring once the page is laid out, gliding as
  before; drawing inside an open batch is a debug assertion; the accessible-name scan
  runs in debug builds only. Settings, Files, the launcher and the popovers build their
  pages in a batch. Measured with the real binaries in the test compositor
  (sash-wm/src/tests/app_startup.rs, ignored; a made-up home): Settings to its window
  440 -> 14 ms (debug), 100 -> 5 ms (release); Files' rebuilds in its first 1.5 s,
  release, 40 / 400 / 2000 files: 195 / 957 / 1095 -> 4 / 11 / 10 ms (debug after:
  15 / 36 / 34 ms). Tests: a page in a batch is laid out once and lands where it would
  without one; the ring glides to the final place (each fails under its mutation).
  The tree's slots: see step 2.
- **sash-ui speed, step 2: the tree's slots and drawing panels (owner, 2026-12-13).**
  - Slots: a removed widget's slot is used again; `NodeId` carries the slot's
    generation, so an id kept after its widget went finds nothing (never the widget
    now in the slot). Building a page 100 times keeps the tree's size (tested; fails
    with no reuse or no generation check). Also freed on removal: a button's second
    text-cache entry (its detail line) and the keyboard's remembered place in a removed
    group.
  - Measured next (sash-files/tests/window.rs, `speed_of_a_scroll_a_click_and_a_redraw`,
    ignored; 1700 x 1380, 2000 made-up files): after step 1 a rebuild cost 1.1 ms
    (release), a full redraw 10.3 ms, 8.7 of it in 16 filled panels: the page-sized one
    6 to 8 ms (tiny-skia's path pipeline over a scratch the size of the shape). So step
    2 drew panels faster instead of rebuilding less (rebuilds are now cheap).
  - `Canvas::fill_rounded` and `ring`: the four corner squares through the anti-aliased
    path as before, the fully covered rest blended directly (opaque rows by doubling
    copies; translucent by source-over with a rounded division by 255). The pixels are
    the same to the bit as the whole shape (property tests over random sizes, radii,
    widths, clips, colours and backgrounds, 600 cases each, also run with 10 000; every
    alpha over every channel value; a one-pixel corner error fails them). Every golden
    unchanged.
  - Full redraw: 10.3 -> 2.9 ms (release); debug 31 ms either way, now spent in
    sash-ui's own per-pixel loops (text and icon masks), which debug builds do not
    optimise: with `[profile.dev.package.sash-ui] opt-level = 2` it is 6.8 ms. Applied
    (owner, 2026-12-13): sash-ui is the one workspace crate optimised in debug builds.
- **Other apps' light or dark (owner, 2026-12-13; docs/appearance-investigation.md,
  option A).** sash-shell is the desktop portal's Settings backend
  (`sash_shell::portal`): `org.freedesktop.impl.portal.Settings` at
  /org/freedesktop/portal/desktop on `org.freedesktop.impl.portal.desktop.sash`
  (asked for without replacing another owner), answering
  `org.freedesktop.appearance` `color-scheme` (1 dark, 2 light; automatic is dark)
  and `accent-color` (the accent of the current mode), with SettingChanged when the
  shell applies new settings; anything else is the portal's NotFound. Started only
  in sash-shell's main. Files: sash-shell/data/sash.portal and sash-portals.conf
  (Settings from sash, then gtk; every other portal from gtk), to be installed in
  /usr/share/xdg-desktop-portal/. The shell never changes the bus's activation
  environment (the user bus may be shared with a nested run or another session).
  Tests: Read, ReadAll (patterns), NotFound, the version property, one
  SettingChanged per changed key, the name on a private bus never taken from another
  owner, and the real xdg-desktop-portal (this machine's 1.22.1) on a private bus
  with scratch directories and the shipped files: started before the backend, it
  answers ReadOne with Sash's value and passes the change on as its SettingChanged
  (fails with sash left out of sash-portals.conf). Limits: the portal must run with
  XDG_CURRENT_DESKTOP=Sash (a portal already started by another session, such as
  Hyprland on the same user bus, keeps that session's configuration); Dolphin and
  other KDE apps follow KDE's colour scheme, not this; GTK 3 apps follow a theme name
  (option B, not built).
- **Qt apps follow it (owner, 2026-12-13).** Apps started by the dock, the launcher
  and Files get QT_QPA_PLATFORMTHEME=xdgdesktopportal unless the session sets its own
  value (`sash_ui::apps`), so Qt and KDE apps (Dolphin) read the portal's light or dark
  when they start (measured with a Qt 6 probe: docs/appearance-investigation.md). Limits:
  a change applies when the app next starts (Qt updates its scheme but not its palette
  live); apps started any other way are untouched; with KDE's own colour schemes and
  Breeze installed, a KDE app's chosen scheme still decides.
  Launched apps also get DBUS_SESSION_BUS_ADDRESS (the shell's, else
  unix:path=$XDG_RUNTIME_DIR/bus when that socket exists): sash-wm's clean environment
  drops it, and Chromium started without it never connected to the session bus, so it
  never asked the portal (found on hardware, 2026-12-13; Qt falls back to the standard
  socket by itself).
- **No edge snapping (owner, 2026-12-13).** A mouse move or resize of a floating
  window no longer pulls its edges onto the screen's edges, the dock's edge or other
  windows' edges (the 13 px edge snapping of M5). `snap_to_edges` and `EDGE_SNAP`
  are deleted; snap zones (halves, quarters, maximize at the top) are unchanged.
  Shift keeps its other use: held at the release, a dragged tile stays floating.
  Test: `drags_never_snap_to_edges` (moves to 5 and 6 px from the edges, a resize to
  4 px from them, no key held; fails with the old code). CLAUDE.md marks the M5, M18c and keybind
  passages superseded (owner's approval, 2026-12-13).
- **Dark mode everywhere (owner, 2026-12-13).** Quick settings' Dark mode was refused
  by sash-wm (only Settings could change a setting), so it changed the shell alone. The
  shell may now change the appearance, and nothing else (`may_set` in
  sash-wm/src/settings.rs; the protocol XML and docs/trust.md say so). sash-wm applies
  it and sends it to every bound client, so the shell, Settings, Files and the window
  bars all follow, whichever side changed it. Tests: `settings_are_read_by_the_shell_and_set_by_settings`
  (the shell's dim and accent refused, its appearance applied and sent to Settings),
  `files_reads_the_settings_and_blurs_and_nothing_more` (Files' appearance refused),
  and `dark_mode_in_quick_settings_is_the_appearance_everywhere` (the real shell's
  switch, reached by the keyboard, and the real Settings app showing light, then dark;
  fails with the old rule).
  - Checks (F2): tools/check-all.sh passes (827 / 819 / 857 tests passed in the three
    configurations, 5 font goldens skipped, cargo deny ok, crate boundaries ok, release
    check ok, trixie glibc floor GLIBC_2.39); similarity skipped (no pinned reference).
    The VM scenarios were not run: the owner stopped them for now (2026-12-13), while
    the focus is on making Sash work well.

- **Settings, the missing parts (investigation, 2026-12-13; nothing built).**
  docs/settings-investigation.md: page by page what Settings lacks and what each part
  needs (services, new settings, the polkit agent, sash-wm work). Proposed order: S1
  (Bluetooth pairing and forget, default sound devices, Network forget and details,
  Storage, About, the shortcut list, clearing recent files: no new settings, no
  sash-wm change), S2 default apps, S3 Displays for one monitor (needs the M9 "no mode
  setting" rule lifted), the rest after its own investigation or milestone. Waiting
  for the owner's answers.

## Settings S1, as built (2026-12-13)

docs/settings-investigation.md, step S1, with the owner's "yes on all".

- Bluetooth: search (stops by itself after 120 s), pairing through an
  org.bluez.Agent1 agent served on the connection that calls Pair (confirm a code,
  show a code or PIN, type a PIN or passkey; only the device being paired is
  answered; 90 s timeout), then Trusted and Connect; Forget (RemoveDevice) asks
  first. At most 32 nearby devices, named ones only.
- Sound: the default output and input, from `wpctl status` (the Audio section only,
  64 KiB cap, 32 devices) and `wpctl set-default <id>` (only ids it listed).
- Network: the wired connection, the IPv4 address and router, Forget for saved Wi-Fi
  networks (asks first). A computer with only a wired device works.
- Storage: statvfs of "/" and of the home folder when it is another drive. New direct
  dependency of sash-settings: nix 0.31 (default features off, "fs"), the same
  version and features as sash-files; no new crate in Cargo.lock.
- About: name, system, processor, memory, graphics maker (by PCI vendor id) and
  kernel, from /proc, /sys and /etc with size caps; read when the page opens, never
  in tests (made-up values there).
- Keyboard shortcuts: a read-only list, generated from sash-wm's keybind table into
  sash-settings/src/app/shortcuts.rs by the same test as docs/keybinds.md (stale
  check; release rows only, "mod" written Super). Shown 12 a page in place of the
  Keyboard page, because Settings' pages do not scroll (known limit).
- Privacy: Clear recent files renames the list to `<list>.sash-cleared`; Undo puts
  it back while the page is open (unless an app wrote a new list since); leaving the
  page, closing Settings or the next start deletes it.
- Updates: a page saying updates come from the system's package manager.

## Settings S2, as built (2026-12-13)

docs/settings-investigation.md, step S2 (owner: "yes on all").

- Default apps (the Apps page): seven roles (web browser, email, files, music,
  videos, pictures, text), each a picker of the installed apps whose MimeType has the
  role's first type (at most 12; NoDisplay entries left out, the current default
  always shown). Choosing one writes every type of the role under
  [Default Applications] in `$XDG_CONFIG_HOME/mimeapps.list` (sash-ui's
  user_files): a temporary file in the same folder, synced, renamed over it; the mode
  kept (0644 for a new file); a symbolic link followed so it stays a link; every
  other line kept byte for byte; a file over 1 MiB, or an id that could break the
  file, refused. Terminal is not a role (no settled standard).
- Startup apps (sash-ui's autostart): the XDG Autostart folders
  (`$XDG_CONFIG_HOME/autostart`, then each `$XDG_CONFIG_DIRS/autostart`), the user's
  file over the system's, `Hidden=true` off (also a short override that has only
  that), OnlyShowIn and NotShowIn against "Sash", at most 64 files a folder. Settings
  lists them (6 a page), switches them (the user's file gets `Hidden=`, copied from
  the system's when there is none), removes the user's own ones with Undo, and adds
  an installed app through a search (a copy of its desktop file).
- At login: sash-wm gives the shell SASH_LOGIN=1 on its first start on the DRM
  backend only (shell_process.rs); sash-shell then starts the enabled entries whose
  TryExec is found, like dock launches (clean environment, unprivileged) but with no
  activation token, so they open unfocused. A shell restart, a nested run and the
  tests start nothing. Real-process test: the real shell with SASH_LOGIN=1 and
  scratch folders starts the enabled entry unprivileged and none of the turned-off,
  other-desktop or overridden ones (mutation-checked twice).
- Known limits: autostart entries with `X-GNOME-Autostart-*` keys or a
  `X-GNOME-Autostart-Phase` are treated as plain entries; DBus-activatable-only
  entries are not started.

## Files F3, as built (2026-12-13)

docs/files-investigation.md, step F3 (owner: tabs, Devices through UDisks2, eject).

- Tabs (sash-files/src/app/tabs.rs): a row of 47 above the toolbar, Sash's bar kept
  (option A). Each tab keeps its place, Back and Forward, scroll position and
  selection; a switch reads the other tab's folder again. Ctrl+T, Ctrl+W (never the
  last tab), Ctrl+Tab, Ctrl+Shift+Tab, Ctrl+PageDown, Ctrl+PageUp; "Open in new
  tab" on a folder's menu; at most 13. Tabs are not remembered. PROPOSALS in
  docs/design.md (a tab at most 233 wide).
- Drives (sash-files/src/drives.rs): UDisks2 on the system bus through zbus 5.19
  (a new direct dependency of sash-files, the crate sash-shell already uses; no new
  crate in Cargo.lock). Blocks with a filesystem, not ignored, not mounted at a
  system place (/, /boot, /efi, /home, swap, snaps); at most 16; polled every 2 s on
  the "sash-files-drives" thread. A press mounts (UDisks2's own rules allow a local
  user to mount removable media) and opens the drive; eject leaves it, unmounts
  every filesystem of the drive, then powers it off (else Eject), and says it can be
  removed. No polkit agent: what needs a password fails and is said (known limit).
  Superseded (owner, 2026-12-19): every drive but the system's plumbing, signals
  instead of polling, mounts that may ask for a password, a plug-in notification
  ("Drives everywhere, as built").
  Labels and mount paths are client text; zbus errors are never formatted (they
  hold paths). Not yet run against a real drive.
- Tests never reach the owner's buses: the drives tests use a stand-in UDisks2 over a
  p2p connection or a fake backend; sash-wm's in-process Files tests use NoDrives;
  every test that starts a real binary now also gets a system bus that does not
  exist (DBUS_SYSTEM_BUS_ADDRESS), which also covers Settings' NetworkManager and
  BlueZ there.

## Settings S3, as built (2026-12-13): Displays for one monitor

docs/settings-investigation.md, step S3 (owner: the M9 rule "mode selection, no
setting" lifted under "monitors").

- sash-wm (display_mode.rs): the offered modes (every non-interlaced size and exact
  rate once, largest then fastest, at most 64), the mode in use and the M9 rule's
  choice (recommended) reach Settings as keys of sash_settings_v1 (version 1, no new
  request or event). Settings sets `monitor.try`; the DRM backend validates it with a
  TEST_ONLY commit (as at startup) before anything changes, and a refused mode
  changes nothing. It is then on trial: unless `monitor.trial=keep` comes within 15 s,
  sash-wm goes back by itself (its own timer: Settings closing changes nothing), to the
  mode in use before the first try even after several tries; if that mode no longer
  passes, the M9 rule's candidates in order. Only a kept choice is saved (state file,
  `monitor.mode`, "automatic" by default), so a crash during a trial never starts the
  next session in it. At startup a kept mode is tried first when the display still
  offers it, then the M9 rule. A revert due while the session is paused or the
  display is off is applied when they come back. Nested: no modes, the window's size.
- Settings: the Displays page, a resolution picker (Automatic, then each size once)
  and a refresh rate picker (the rates at the size in use). On trial a notice with Go
  back and Keep (undo, not a dialog); after a choice the keyboard stays on the
  picker's row, never on Keep. Scale, night light and more than one display: later.
- Tests: the trial end to end over the protocol with a stand-in backend (refusals,
  the shell refused, the revert to the first kept mode, keep, automatic, the revert
  with Settings gone, nothing saved before keep), nested, the state file; the offered
  list; the page (goldens viewed, focus never on Keep). Two mutations caught.
- Not verified: the DRM path has not run (no VM run for this step, nothing on the real
  display): the mode switch itself, the revert during a pause or with the display off,
  and the kept mode at startup are untested on hardware or in the VM.
- The resolution choices are paged (2 lines a page, as many as fit the width), checked
  with 20 and 64 sizes at the test window and the window's least size (720 x 480).
- Open, for the owner: renderer recovery against a trial. A mode can pass its
  TEST_ONLY commit and still fail the real commit or never flip; recovery then retries
  (0.5, 1, 2 s), rebuilds once and gives up, so sash-wm could exit within about 4 to 6 s,
  before the 15 s revert. Proposal: while a mode is on trial, a renderer failure or the
  flip watchdog reverts the mode first and does not count as a recovery failure (the
  revert done inside the DRM backend). Not built: the recovery rules are the owner's.

## The polkit agent: investigation (2026-12-13)

docs/polkit-investigation.md. An agent needs no new crate (zbus and std: a D-Bus object
plus polkit-agent-helper-1's line protocol); proposed in sash-shell with the prompt as an
overlay layer surface with exclusive keyboard; the fake-prompt problem stays a known
limit with mitigations; both helper modes (setuid on trixie's 126, socket-activated
without setuid from 127; the host's 128 is socket-only). Open: the socket's framing.
Steps P1 (agent and prompt) and P2 (Date and time, computer name, Wi-Fi for everyone).
Waiting for the owner.

## P1: the polkit agent and its prompt (2026-12-14)

- sash-shell/src/polkit/: org.freedesktop.PolicyKit1.AuthenticationAgent on the system
  bus, registered for the session (XDG_SESSION_ID) with the locale; one worker thread,
  every BeginAuthentication its own zbus task (a waiting one never blocks a cancel). At
  most 8 pending; a cookie empty, over 4096 bytes or with a line break, a duplicate, or
  no listed identity with a name is answered Failed at once. Identities: groups expanded
  from /etc/passwd and /etc/group, each user once, the current user first, at most 16.
  The requester is /proc/<polkit.subject-pid>/comm (64 bytes).
- The helper: /run/polkit/agent-helper.socket when it exists (polkit 127 on, written
  `user\n` then `cookie\n`), else /usr/lib/polkit-1/polkit-agent-helper-1 <user> (trixie's
  126, setuid) with an empty environment, then `cookie\n`. Lines capped at 4096 bytes.
  SUCCESS answers Begin; FAILURE after an answer shows "That did not work" and starts a new
  conversation for the same person (the user answers again: the agent never re-sends a
  password; this refines the investigation's "never retries by itself"); FAILURE or no
  helper before any answer ends the request (no loop). Cancel closes the helper (the
  socket shut, or our child killed by its handle) and answers Cancelled.
- The password: a `Secret` (no Debug, Display or Clone, zeroed on drop), written as two
  writes; the field is emptied when it is sent. sash-ui's text field keeps a plain
  String while typing (known limit). Nothing in the agent, the prompt or the shell's side
  logs anything.
- Registered only when sash-wm runs its own session (DRM): sash-wm passes
  SASH_OWN_SESSION=1 to every shell start there. A nested run never registers, so it
  never answers for the host's session.
- The prompt (sash-shell/src/authenticate.rs, shell/auth.rs): a full-screen overlay with
  exclusive keyboard, the scrim black 55% (sash-theme SCRIM, PROPOSAL), the card of
  docs/design.md "Authentication prompt" (PROPOSAL). One request at a time, the rest wait
  in order. Enter authenticates, Escape cancels; a surface the compositor closes cancels
  the request. sash-ui gained `Ui::set_transparent` (no background drawn).
- Tests: 18 in polkit (p2p connections, a stand-in helper socket and a /bin/sh stand-in
  helper, a private dbus-daemon for registration), the prompt's goldens dark and light at
  1, dark at 1.5 and 2, and its behaviour (Enter sends once and empties the field, busy
  sends nothing, Escape cancels, Debug never shows the password). Made-up names only.
- Not verified: nothing has run against real polkitd 126 or 128 (no VM run). The shell's
  wiring (shell/auth.rs) has no test of its own (the test helper modes are unit-test
  only). Users only in LDAP or systemd-homed are not offered. polkitd restarting is
  followed since 2026-12-19: the agent watches the Authority's owner, cancels what was
  pending when it goes away, and registers with a new owner (answering only it); test
  `a_restarted_authority_is_registered_with_again`.

## P2: the pages that need an administrator (2026-12-14)

- New setting `clock.24_hour` (on or off, default on: the clock as it was), on the
  closed list by the owner's approval (2026-12-13; the key proposed here). sash-ui's
  `clock::set_24_hour` sets how `Local::time` writes times ("14:30" or "2:30 PM"); the
  shell applies it to the dock, the banners, the launcher and the calendar.
- sash-shell/src/system/host.rs: systemd-timedated (the time zone, automatic time,
  ListTimezones, at most 1024 zones of `[A-Za-z0-9_+-/]`, 64 bytes) and
  systemd-hostnamed (the static name, checked as 1 to 63 of `[a-z0-9-]`, no hyphen at
  either end, before it is sent), on its own thread. Changes are sent with
  interactive = true on a connection with a 300 s limit (the polkit prompt waits for
  the person); reads have 5 s. zbus 5.19 has no default method timeout. Refusals
  (polkit's errors, AccessDenied, InteractiveAuthorizationRequired) are told apart
  from failures.
- Wi-Fi for everyone: `WifiRequest::JoinForEveryone`; the new connection has empty
  `connection.permissions` (psk-flags 0: NetworkManager keeps the password in its own
  root-only file); NetworkManager asks polkit for settings.modify.system. A refusal is
  `Joined::NotAllowed`. A network already saved keeps whom it is saved for.
- Settings: a Date and time page (System, after Keyboard and mouse): the 24-hour
  clock; automatic time; a region picker, then that region's zones, paged. About gains
  a Computer name card with Rename (the field starts empty: the current name is client
  text, never read back). The Network page's password row gains "Save for everyone on
  this computer". While a change waits for the password, "Waiting for an
  administrator's password..." shows; a refusal says it needs one.
- Tests: host (validators, zone filtering, the thread with a fake, stand-in timedate1
  and hostname1 on p2p connections checking the exact arguments, interactive = true,
  a change slower than the read limit, refusals), Wi-Fi for everyone (the dictionary,
  a refusal), Settings (the page, its goldens, zones paged and in their region, the
  rename checked and sent, the join for everyone). Every Settings golden re-blessed for
  the new sidebar row (checked: only the sidebar changed, and the Network page's new
  row).
- Not verified: nothing ran against the real services (no VM run). Whether
  timedated, hostnamed or NetworkManager give up before the person types (sd-bus has
  its own limits on the service side). A join for everyone holds Settings' Wi-Fi
  thread while the prompt shows. Setting the date and time by hand is not offered
  (automatic time only); the time zone list is English names from tzdata.

## Files: no Compact (owner, 2026-12-14)

The "Compact" button and the compact view are removed from Files (a remembered
compact=on is ignored). Goldens re-blessed for the toolbar.

## The App store: investigation (2026-12-14)

docs/app-store-investigation.md (mockup 16). Proposed: a crate `sash-store` shown as
"App store"; step A1 Flatpak from Flathub with user installations (no polkit), the
`flatpak` CLI on a worker thread, the catalogue from the local AppStream file
(roxmltree and flate2, already in the tree, as direct dependencies), no web data
(no featured, picks, top charts, ratings, reviews or screenshots); A2 icons and
XDG_DATA_DIRS for Flatpak apps; system installs, PackageKit and web data later.
Waiting for the owner.

Answered (owner, 2026-12-14): "Software" (`sash-software`); started like Files; Flatpak
always; no network besides flatpak's; Flathub ensured for the user; installs keep
running after the window closes. Steps W1 and W2 (CLAUDE.md, "Software").

## Software W1, as built (2026-12-14)

- sash-wm: `Role::Software` (trust.rs) with Files' privileges (sash_settings_v1 and
  sash_blur_v1 only; `Set` refused); `/usr/bin/sash-software` on the fixed list
  (`Program::Software`); sash_shell_v1 version 4 adds `start_software` (no arguments,
  one instance). Tests: `software_reads_the_settings_and_blurs_and_nothing_more`,
  `start_software_starts_nothing_when_software_is_missing_or_running`, the real-process
  `software_started_for_real_reads_settings_and_its_apps_get_nothing` (shared with
  Files').
- sash-ui: `Command::StartSoftware` / `Ctl::start_software` (only on version 4); a
  built-in "Software" entry (`sash-software.desktop`, icon `system-software-install`);
  `IconLoader::app_file`: an icon file an app confined to a folder of its own with
  `IconPath::check`, without the theme-root and owner checks, with the same caps and
  its own cache key (the catalogue's icons live in the user's
  ~/.local/share/flatpak). Test:
  `an_app_file_outside_the_theme_roots_is_drawn_only_through_app_file`.
- sash-shell: the entry when /usr/bin/sash-software exists; activating it raises an
  open Software window or asks sash-wm to start it.
- sash-software:
  - `catalog`: the user's Flathub AppStream file (gzip) with roxmltree and flate2;
    caps 32 MiB compressed, 128 MiB XML, 5 000 000 nodes, 16 384 components, 8
    paragraphs of at most 1000 bytes, 4 KiB per element, 32 keywords; the app id from
    the `<bundle>` ref (143 of Flathub's 3399 differ from `<id>`), checked (starts with
    a letter, no empty parts: never an option); English text only; icons by plain name
    from `icons/128x128` (64 as fallback), regular files only. Flathub's real file
    (measured 2026-12-14: 11.6 MB, 53.4 MB XML, 1.91 M nodes, 4873 components) loads
    in 262 ms in release at a peak of about 225 MiB, so the window loads it on a thread
    of its own.
  - `flatpak`: a worker thread running /usr/bin/flatpak with a clean environment
    (HOME, XDG_DATA_HOME, XDG_RUNTIME_DIR, the session bus address, PATH=/usr/bin:/bin,
    LANG=C.UTF-8), always `--user`: Prepare (Flathub added with `remote-add --user
    --if-not-exists` when missing, then `update --appstream`), Installed, Updates,
    Permissions (`remote-info --show-metadata`, or `info` once installed), Install,
    Remove, Update (one app or all), Cancel (kills the running job). Jobs run with
    `-y` (flatpak 1.16 prints percentages only then), one at a time; their stderr is
    discarded, queries keep at most 64 KiB of it to tell "offline" apart (a
    heuristic: only "Could not resolve hostname" was seen).
  - The window (docs/design.md, "SOFTWARE"): Discover from the newest releases,
    categories, search, Installed, Updates with the count, the app page (facts,
    About, the sandbox's permissions as chips), Install, Open (with an activation
    token, from the exported desktop file), Remove, progress, Cancel. Closing it
    while a job runs keeps the process until the queue is done.
  - Tests: 25 unit tests (parsing, caps, hostile XML, the stand-in flatpak: argument
    lists, progress, cancel, the environment); window tests on a made-up catalogue
    (goldens of Discover at 1, 1.5 and 2 and of an app page and Updates, dark and
    light; names; browsing; the job flow; the states without a catalogue; hostile
    text). Nothing runs the real flatpak.
- Known limits: progress of `update -y` and of installs pulling a runtime is not
  verified against real output; the offline test is a heuristic; `remote-info`
  reads the `stable` branch; Open finds the desktop file under ~/.local/share
  (not XDG_DATA_HOME); Discover does not scroll (it shows the list rows that fit);
  installed apps reach the launcher and dock only with W2.

## Software W2, as built (2026-12-14): Flatpak apps in the launcher and dock

- Desktop files: `Apps::scan` reads the XDG data folders, then Flatpak's two export
  folders (`<data home>/flatpak/exports/share`, then `/var/lib/flatpak/exports/share`),
  each once (flatpak's own profile script may have put them in XDG_DATA_DIRS already:
  they stay where the session put them), last so an app from Flatpak never hides a
  system desktop file of the same id. Exec lines are flatpak's own
  (`/usr/bin/flatpak run … @@u %U @@`), started like every app.
- Rescans: `Apps::rescanned` reads the same folders again when one of their
  `applications` folders changed (its modification time; changes only inside
  subfolders are not seen), keeping the pins and the built-in apps. The shell rescans
  when the launcher opens and when a window appears whose app has no entry (an app
  opened from Software right after installing it), never during a dock drag; an
  open menu of an app is closed first; the dock's tile order is mapped by desktop
  file id (`Dock::remap`).
- Icons: the system loader also looks in both export icon trees (after
  /usr/share/icons, the system's first). The trust check is per folder: a file is read
  only if, with links resolved, it lies inside /usr/share/icons or /usr/share/pixmaps
  (root's files), /var/lib/flatpak (root's) or the user's `<data home>/flatpak` (the
  user's own files); the exported icons are links into the installation's app
  folders, so the installations are the folders, never just their export trees. The
  SVG and PNG caps are unchanged. This lifts the Flatpak part of the E3 known limit;
  ~/.icons and ~/.local/share/icons still give the fallback.
- Software's Open finds the exported desktop file under the data home
  (`$XDG_DATA_HOME`, else ~/.local/share), as the scan does.
- Tests: `flatpak_folders_come_last_once`, `the_data_home`,
  `the_stamp_changes_with_the_applications_folder`,
  `a_rescan_finds_a_new_flatpak_app_and_keeps_the_pins` (sash-ui);
  `flatpak_exported_icons_are_read_inside_their_installation_only` (a made-up
  installation with an export link; mutation-checked: dropping the inside-the-folder
  check fails it; the owner rule for the user's folder cannot be mutation-checked
  without a file of another user, which a test cannot make);
  `a_rescanned_list_keeps_the_tile_order` (sash-shell; mutation-checked).
- Known limits: FLATPAK_USER_DIR and extra system installations
  (/etc/flatpak/installations.d) are not read; whether flatpak hands the activation
  token to the sandboxed app depends on flatpak (not verified here).

## Settings: the remaining pages, investigation (2026-12-14)

docs/settings-pages-investigation.md: per-app volume (small, no setting), night light
(the CRTC gamma ramp or a final colour pass; new settings proposed), a lock screen
before idle and power (screen off and sleep would otherwise leave the session open;
new settings proposed), app permissions (toggles on Software's app page, Settings
linking there; or a crate question), editing keybinds (large), then scale and
arrangement as milestones. Waiting for the owner.

## Software: a real run of the worker (2026-12-14)

Software's flatpak worker (the code the window uses) driven by a scratch program in a
throwaway debian:trixie container against flatpak 1.16.6 and Flathub (nothing on the
owner's machine): Prepare added Flathub and fetched the catalogue (3397 apps, loaded
in 264 ms); permissions read before and after installing (files: home, network,
graphics for OpenTTD), a made-up id gives PermissionsUnknown; an install cancelled at
its first progress ends Cancelled with nothing installed; OpenTTD installed with its
runtime in 27 s, progress rising from 0 to 100 % across both (the per-step sums
hold); the exported desktop file found (`/usr/bin/flatpak run --branch=stable
--arch=x86_64 --command=openttd org.openttd.OpenTTD`); update one and update all Ok;
remove Ok, a second remove Failed; with no network at all Prepare reports Offline;
without flatpak, NoFlatpak. Found: the window asked for the installed and update
lists after each job, which the worker already does (removed). Not run: the window
itself (it needs a display), and focus of an app opened from it.

## Window manager requirements: what is left (2026-12-14)

Built: decisions 1 to 4 (gaps and edges, M18a; the two settings; sloppy focus, M19a;
placement at the pointer, M19b and M19c), minimize (the window keeps its leaf as a
placeholder) and needs-attention. Left:

- **G1, decision 5: only windows the user started take focus.** Today a window with
  no token still takes focus when it maps unless the typing guard holds it back
  (M19a, "interim until E5"). G1: a window takes focus and the pointer placement only
  with a valid token from sash-shell (single use, 34 s); any other opens unfocused in
  the default spot with needs-attention in the dock; the typing guard goes. Blocked on
  open question a (apps started from a terminal have no token: with G1 as written
  they would never get focus).
- **G2, decision 6: snapped groups.** Snapped windows on a monitor form a tree of
  zones built with the tiling rectangle code; dragging a shared edge moves the
  neighbours (mouse and keyboard), an outer-edge resize or a move unsnaps, minimum
  sizes stop the edge, overlapping floating windows are not members; zones limited to
  halves, thirds and quarters (thirds are new). No open question blocks it.
- Open questions, as recorded: a (terminal apps: a new window whose process descends
  from the focused window's process counts as user-started), b (minimize in tiling:
  the proposal releases the tile, which differs from what was built in E5, where the
  leaf stays as a placeholder), c (raise on focus in floating mode: proposed no), and
  whether resize zones return on screen edges now that those edges have their border.

Proposed order: G2 first (decided, unblocked), then G1 once question a is answered.

## Per-app volume (2026-12-14)

First of the remaining Settings pages (docs/settings-pages-investigation.md; the owner
left the order to Claude, who took it first as the smallest).

- sash-shell `system::audio`: `parse_status` also reads the "Streams" block of `wpctl
  status` (a stream with a port to an output, ` > `; capture streams, streams with no
  port and odd lines are skipped), at most `STREAMS` = 16; each stream's level by
  `wpctl get-volume <id>`; `set_stream_volume` and `set_stream_mute` only on an id
  `status` lists at that moment. Stream names are client text (never printed).
- The system thread: `SetStreamVolume`, `SetStreamMute` (merged like the device
  levels, the list read back after) and `WatchStreams(on)`: while on, the list is read
  every `STREAMS_POLL` = 2 s and sent only when it changed. Measured on the host
  (read-only runs): `wpctl status` 5.4 ms p50, `get-volume` 4.9 ms p50; a poll is
  about 5 ms + 5 ms per app (at most about 85 ms at 16 apps), on the system thread,
  never the UI thread. Quick settings never asks for the list.
- Settings' Sound page: the Apps section (docs/design.md, PROPOSAL); the watch starts
  when the page opens (also at startup on it) and stops when it is left; a level change
  is shown at once and a read-back within 1 s of it keeps the shown value; a read that
  only changes levels moves the sliders in place (a drag is never cut off); a change
  in the apps or mutes makes the page again. Accessible names "Volume of <app>" and
  "Mute <app>" (client text).
- Tests: the Streams parser (made-up names, the real layout), a stand-in wpctl for
  stream reads and sets (never the machine's audio), the watch sends on change only
  (mutation: sending every poll fails it), the Settings page (in place, the hold, an
  app leaving, none, the watch on page change; mutation: always rebuilding fails it),
  a golden.
- Not done: a stream's app icon (wpctl gives none without `inspect`, which is never
  run); recording streams (microphone per app).
- Found by the check run: "Text file busy" in sash-shell's keep-awake test (a stand-in
  script run while another test thread had forked with it still open for writing),
  made likelier by the new stand-in tests. sash-shell's tests now write stand-in
  scripts through `test_script::write`, which waits until the script runs (as the
  polkit and flatpak tests already did).

## Night light (2026-12-14)

Second of the remaining Settings pages. The hardware check the investigation asked for,
done read-only with tools/drm-probe.py (now printing each CRTC's colour properties):
the NVIDIA card (nvidia-drm) offers a legacy gamma size of 1024 and the atomic
GAMMA_LUT (1024), DEGAMMA_LUT and CTM on every CRTC; the AMD card 256 and GAMMA_LUT
4096. So the ramp, not a colour pass.

- sash-wm `night_light.rs`: the settings `night_light` (off, on, scheduled),
  `night_light.from` and `.to` ("HH:MM", half hours; default 20:00 and 07:00),
  `night_light.warmth` (4500, 4000, 3400 K; default 4000); the schedule (a range may
  cross midnight; equal times mean never; no local time means daylight); the
  black-body factors (the curve fit Tanner Helland published for colour temperature
  to RGB, written here from its formula: three logarithm fits, normalised to 6500 K);
  the ramp (each channel's encoded value scaled; non-decreasing, 0 to 65535, sized
  from the CRTC). Local time through the C library's localtime_r with tzset each read
  (as sash-ui's clock; sash-wm never depends on sash-ui), so a new time zone is
  followed. While scheduled, a 60 s timer reads the clock again (after a sleep, a clock
  change or a zone change, within a minute); otherwise no timer. The timer's switches
  draw no frame (tested by counting frames); a change made in Settings draws one, as
  every setting change does.
- `night_light.available` ("yes"/"no") is sent with the settings; it cannot be set
  (a new read-only key, like the monitor's).
- The DRM backend: the ramp through drm-rs `set_gamma` on the CRTC in use (the
  kernel turns the legacy call into a GAMMA_LUT commit for atomic drivers). A pure
  decision (`gamma_step`, unit-tested): nothing when the CRTC already has it or the
  driver refused that value; wait while a page flip is pending, the session is paused
  or the display is gone; else set. It is asked after every completed flip, so a
  ramp waiting for a flip goes on then, and costs nothing when nothing changed. The
  ramp size is read once per modeset. A refusal is logged once and that value is not
  tried again until it changes, a resume or a modeset; Settings is told
  "unavailable". Set again after a resume, a reconnect and every mode switch
  (Smithay's state resets leave GAMMA_LUT alone, so sash-wm also sets daylight at
  startup, clearing a ramp another program left). Daylight is attempted at a session
  pause (DRM master is often already gone then: logged at debug level, the console
  may stay warm while switched away) and set when sash-wm exits: the backend's drop,
  which runs on a normal quit, SIGTERM, SIGINT and SIGHUP (they end the event loop) and
  after giving up on the renderer; no Rc cycle keeps the backend alive. Nested: no CRTC,
  "unavailable".
- Settings: the Displays page gets a Night light row (what is chosen, Change) that
  opens its own view (docs/design.md, PROPOSAL): the page does not scroll, and with
  the four pickers inline the lower rows were cut off at the window's least size. The
  "Not available yet" group became the Display heading's note. Search finds "night
  light".
- Tests: the schedule (each end, across midnight, equal, no clock), the factors, the
  ramp at sizes 2 to 4096, time parsing, the ramp decision; harness tests with a
  stand-in ramp (each change reaches it, the schedule around the real local time, the
  timer only while scheduled, refusals, the shell may not set it; the clock's tick
  changes the ramp with no frame, mutation: a redraw in the tick fails it) and nested
  (unavailable, still kept); Settings: the summary on both clocks, the view opens and
  closes (Back, Escape) with the keyboard where it was, the pickers send the keys,
  every half hour reachable, everything inside the window at 1220 x 980 and 720 x 480
  (the Displays page with a mode on trial; the view with all pickers closed, and with
  either time picker open, on both clocks), the unavailable line; goldens.
- Not verified: setting the ramp on real hardware. Nothing runs on the real display
  here and the VM runs are off (virtio-gpu has no ramp anyway). The owner's check on
  the console: Night light "Always on" (the screen warms at once), each warmth,
  Scheduled around now and not; a VT switch away and back (warm again on return); a
  monitor power-off and on; quit with mod+Shift+E (the console in daylight); the
  log's "gamma ramp" lines.
- Known limits: a crash (not a clean exit) can leave the console warm until sash-wm
  starts again; no fade (an owner's question); captures (the debug offscreen capture)
  show the colours untinted, as the ramp is applied after them; one monitor only.

## Session lock, L1 (2026-12-14)

The first step of the lock screen (docs/lock-screen-investigation.md, the owner's answers
there): sash-wm's locked state. No lock screen yet (L2), so nothing locks in a real
session.

- ext-session-lock-v1 served by sash-wm itself (session_lock.rs), not through Smithay
  0.7's `SessionLockManagerState`: Smithay keeps one list of locked outputs for the
  whole display, emptied only by a clean unlock, so a shell that crashed while locked
  could never lock again (`duplicate_output`), and it calls `unlock` for a lock it never
  confirmed. Read in Smithay 0.7.0's source, `session_lock/lock.rs`.
- The global is the shell's role only (`trust::shell_only`); Settings, Files, Software
  and ordinary clients do not see it, a guessed bind fails (tested).
- One gate for drawing: `render::output_elements` returns only the lock surface while
  the lock is active (asked for or confirmed). Every path draws through it: nested,
  DRM, the debug capture; blur, the drag icon, popups, layer surfaces, the snap preview
  and the fullscreen backdrop are inside it. A client's cursor image is drawn only if it
  is the locker's; the arrow stays.
- One gate for input: the keyboard goes to the lock surface only
  (`sync_keyboard_focus`), the pointer hits only it (`pointer_hit`, which the motion,
  the pointer refresh and sloppy focus use); no window is activated; every key but the
  VT switch reaches the lock surface (no keybind, global ones too: quit, the launcher,
  the shell restart, the terminal, the debug hotkey); a press does nothing but reach it
  (no mouse binding, focus, raise or decoration). At the request, drags (window and
  drag and drop), popup grabs and a mod+Tab cycle end and the cursor goes back to the
  arrow. The clipboard is offered to nobody (the locker holds the keyboard; the M10
  rule would offer it the selection).
- `locked` is sent once a frame drawn locked has been presented (DRM: its page flip;
  nested: its submission; a frame with no damage counts, the screen already shows it),
  or at once while the output shows nothing (DRM: the session paused, the connector
  lost), since the first frame after either is drawn locked. Nested with the host window
  hidden, `locked` waits (development only).
- Only `unlock_and_destroy` on the confirmed lock unlocks; on any other lock it is the
  protocol's `invalid_unlock` (the client is cut off). A second lock while one is held
  gets `finished`. A locker that goes away (crash, disconnect, destroy, or a protocol
  error) leaves the session locked, the clear colour drawn; a new lock from the shell is
  confirmed at once. While locked the shell is restarted with no cap, at the longest
  backoff (4 s).
- The lock surface gets the output's size, and a new configure when it changes; the
  protocol's errors (commit before the first ack, a buffer of the wrong size, a null
  buffer, a surface with a role, a second surface for the output) are posted.
- Tests (harness, a test locker client): only the shell sees it; lock and unlock with
  `locked` only after a frame; a dark output confirms at once; every key row of the
  table does nothing while locked and its key reaches the lock surface, the mouse rows
  start nothing; a new window, an exclusive overlay, pointer motion and a drag in
  progress take nothing; the selection is not offered; a crashed locker leaves the
  session locked and a new one takes over; a second lock is refused; an unconfirmed
  unlock unlocks nothing; the protocol errors; the output size; the uncapped restart.
  GPU (headless, by hand: `cargo test -p sash-wm -- --ignored gpu_lock`): a red window,
  an overlay and the frame drawn while locking and once locked: no pixel of theirs. Five
  mutation checks (each gate removed in turn) each fail a test.
- After a review: a button held when the lock starts loses its grab (its motion and
  release reach no window; a close button pressed then does nothing on release); no
  decoration is hovered while locked (no resize cursor shows where a hidden window's
  edge is); frame callbacks and presentation feedback go to the lock surface only (the
  hidden windows get none); the lock surface's wl_surface destroyed first leaves the
  session locked with nothing focused; keys typed while locked are not recorded at all
  by the debug recorder (a test with full key names). Each has a test that fails with
  the fix removed.
- Not verified: DRM on hardware (a lock during a VT switch, a page flip's timing). On a
  display disconnect the CRTC keeps the last frame; a monitor powered back on may show
  it until the connector re-check redraws (to check on hardware).
- Open: a lock asked for whose locker goes away before `locked` (a crash, or the
  protocol's own `destroy` of an unconfirmed lock) leaves the session locked; nested
  (no VT switch, quit off) a development run then needs the shell to lock again or a
  kill from outside. The restarted shell learns that it must lock in L2 (the
  `session.locked` key of the investigation, not built in L1).
- Also fixed (found by tools/check-all.sh, a failure in one of three runs): Software
  could lose a job's last percentage. The worker saw flatpak exit before the thread
  reading flatpak's output had passed on its last lines; it now waits for that thread to
  reach the end of the output (at most 1 s) before ending the job.

## Session lock, L2 (2026-12-14)

The lock screen in sash-shell and the keys (the owner's answers in
docs/lock-screen-investigation.md; the owner's go-ahead: mod+L locks, mod+arrows focus
tiled windows and snap floating ones, mod+Shift+arrows swap, DM Sans, notifications on
the lock screen, the password view designed to match the theme).

- Keys (sash-wm/src/keybinds.rs, docs/keybinds.md regenerated): mod+L `Lock` (a global
  action, so it works while the launcher holds the keyboard; nothing while locked, as
  every keybind); mod+Left/Down/Up/Right `FocusOrSnap`: the focused window tiled (and
  not maximized) moves focus to its neighbour, otherwise the M5 snap table;
  mod+Shift+arrows swap. mod+H/J/K/L and mod+Shift+H/J/K/L are free now. The resize keys
  (mod+Ctrl(+Shift)+H/J/K/L) are unchanged.
- sash_shell_v1 version 5: a `lock` event. sash-wm sends it on mod+L, and when a shell
  binds while the session is locked with no locker (the restarted shell locks again at
  once; the investigation's `session.locked` key is not needed).
- sash-ui: the session lock on the client side (SCTK's `session_lock`):
  `Ctl::lock_session` makes the lock surface with the request (so the lock screen is in
  the first locked frame), `Ctl::unlock_session` unlocks; `ShellEvent::{LockAsked,
  Locked, LockFinished}`. `Ctl::destroy` never destroys the lock surface. Dropping the
  lock without `unlock_session` sends `destroy`, which leaves sash-wm locked (fails
  secure). `Ui::set_overlay` draws a tree over what the app drew first; `canvas::blur`
  (three box passes each way) and `canvas::saturate` (the CSS matrix).
- sash-text: a `Family` (Manrope, DM Sans) and `tracking` in `Style`; DM Sans
  (variable, wght 100-1000 and opsz 9-40, OFL) embedded beside Manrope from google/fonts
  (`ofl/dmsans`, commit 97b86ff6; hashes in sash-text/fonts/README.md, NOTICE). The
  optical size follows the text size (a glyph cache key field).
- The lock screen (sash-shell/src/lockscreen.rs; docs/design.md, "LOCK SCREEN"): the
  mockup's idle view, and the active view (PROPOSAL): the field, Unlock, the message
  line and Sleep, Restart, Power off (the last two ask first). The wallpaper, scrim,
  text shadows, glass (the wallpaper blurred and saturated in the shell: nothing of the
  session is behind a lock surface) and avatar are drawn under the tree, cached per
  scale. Idle after 15 s with no input (the field emptied); the key or click that wakes
  it is not typed. Cards: notifications since the lock began, per app, at most 3, no
  text of theirs, the icon only by theme name; none with Do not disturb.
- The password (sash-shell/src/pam.rs): sash-shell's own PAM FFI (libpam,
  `pam_start_confdir`, `pam_authenticate`, `pam_setcred(PAM_REFRESH_CRED)`, `pam_end`),
  service `login`, on a worker thread; the password is a `Secret` from the moment the
  field gives it up. PAM's own messages (pam_faillock) show as client text. Only PAM's
  yes unlocks. libpam0g-dev joins the trixie build packages.
- Triggers: mod+L; Lock in the launcher and in quick settings (no longer unavailable);
  Sleep (the launcher, quick settings) locks first and suspends once locked; logind
  (sash-shell/src/system/session.rs, only with SASH_OWN_SESSION=1: nested, logind is the
  host's): the session's `Lock` signal (`loginctl lock-session`) and `PrepareForSleep`
  with a delay inhibitor, let go once locked and taken again on waking. logind's
  `Unlock` is not followed.
- Tests: the view (idle and active names, Enter, Escape, the questions, at most three
  cards, both views drawn at 1, 1.5 and 2 from caches identically); PAM
  through test services (never the owner's password or /etc/pam.d); logind through a
  stand-in on a socket pair (only our session's Lock, the inhibitor's pipe closed on
  release, a new one on waking); end to end in the harness
  (`mod_l_locks_and_only_the_password_unlocks`: the real shell code, mod+L, the waking
  key not typed, a wrong password stays locked, the right one unlocks); sash-wm's key
  and lock tests; the shell's restart while locked asks it to lock.
- Known limits: Caps Lock is not shown (sash-ui has no lock-key state); tabular figures
  are not applied to the time; the avatar's gradient is vertical (the mockup's is at
  160 degrees); the field's text is cleared but its old buffer is not wiped in
  sash-ui; one output (sash-wm drives one). A restarted shell locks again with a new
  start time, so the cards of notifications from before the restart are gone.
- Renders (a made-up wallpaper, name and notifications): docs/screenshots/lock-idle-x1.png
  and docs/screenshots/lock-active-x1.png (`SASH_LOCK_RENDER=<dir> cargo test -p
  sash-shell lockscreen` writes them at 1, 1.5 and 2).
- After a review: logind's delay inhibitor is let go only while a sleep waits (a lock
  with no sleep keeps it for the next one; a lock that cannot happen or is refused lets
  a waiting sleep go); PAM's yes before sash-wm confirmed the lock unlocks once it does;
  the lock screen's animations get frames. Tests
  `the_sleep_inhibitor_goes_only_when_a_sleep_waits` and
  `a_restarted_shell_locks_again_and_unlocks` (the real shell dropped while locked:
  "locked, no locker"; a new one locks at once with a sized lock surface and unlocks).

### Session lock, L2: motion, no scrim, key repeat (owner, 2026-12-14)

The owner asked for the lock screen without the dark top and bottom, animated in and
out, a password view that does not appear and vanish at once, and Backspace that
repeats when held.

- The scrim is gone (the drawing, `LOCK_SCRIM` and `LOCK_SCRIM_STOPS` in sash-theme,
  its test, docs/design.md). The text shadows remain.
- Drop and rise, in sash-wm (sash-wm/src/session_lock.rs `lock_arrival`,
  sash-wm/src/render.rs, sash-wm/src/ghosts.rs `LockMotion`): from the request, the
  session stays drawn, frozen (no input, no frame callbacks; the lock surface alone
  gets them), until the lock surface's first buffer, at most 500 ms (`LOCK_WAIT`);
  then the lock surface drops from above over 233 ms, eased; `locked` is sent with the
  first frame after it is in place. On unlock the lock surface's last textures rise
  off the top over 233 ms (ease-in) over the session, which is live at once.
  Animations off, an output that shows nothing, or no picture after the wait: as
  before (only the lock, at once). This differs from the CLAUDE.md wording "From the
  request on, nothing of the session is drawn": proposed wording is in the report.
- The password view, in sash-shell (sash-shell/src/lockscreen.rs): both views are
  always in the tree, in one place (a stack under the name, and one in the bottom
  right for the power buttons and the question). What leaves fades out in 144 ms and
  is inert at once (no focus, no hit, not announced); what arrives fades in and rises
  13 px in 233 ms and takes input at once. The slot under the name is as tall as the
  view shown, so the view ends 76 from the bottom as in the mockup and the block
  glides by the difference (233 ms): at once on waking, after the fade on going idle
  (sash-ui's layout cuts a child to its parent, so the slot keeps the password view's
  height while it fades). A question opens on Cancel (Enter again never confirms). The glass and
  text shadows under the tree follow the drawn place and opacity. Changes in place
  (the clock, the message, the cards, the status) no longer rebuild the tree. The
  glass is sampled from the wallpaper blurred once at a quarter of its size (per size
  and scale), so a moving piece costs a bilinear sample, not a blur.
- sash-ui: `Ui::set_inert`, `Ui::fade` and `drawn_opacity` (a widget and its subtree
  drawn at an opacity: the pixels under it are kept and blended back), `Ui::slide_by`
  (a subtree glides, a running glide goes on from where it is drawn), `Ui::set_height`,
  `Ui::natural_size_of`, `Ui::scale`; the focus ring follows a gliding widget; `Canvas::snapshot` and `blend_back`, `Ctl::now`
  (the runtime's clock, for animations started from a wake-up). A zero-length fade is
  at once.
- Key repeat: sash-ui's keyboard uses SCTK's client-side repeat on the loop
  (`get_keyboard_with_repeat`) at the rate sash-wm sends (600 ms, 25 a second); every
  sash-ui app gets it (the dock, the launcher, Settings, Files, Software). Only
  arrows, Backspace, Delete, Page Up and Down, and text repeat; Enter, Space, Escape,
  Tab, Home, End, the menu keys and Ctrl shortcuts never do (a held key never presses
  a button again). `Ctl::stop_repeat` stops the held key until it is pressed again:
  the key that wakes the lock screen, held, is not typed. The repeat keeps a loop handle in
  the keyboard's data, so `Runtime` takes its connection out of the loop on drop (a
  dropped runtime otherwise kept its connection open; found by
  `a_restarted_shell_locks_again_and_unlocks`).
- Tests: `the_lock_screen_drops_in_before_locked` (sash-wm, motion on, a frozen clock:
  the wait, the drop, `locked` only after it, the 500 ms limit);
  `gpu_lock_drops_in_and_rises_off` (ignored without a GPU, run by hand: the session
  drawn while waiting, the drop from the top with the session under it and not counted
  as the locked scene, only the lock in place, the rise off the top after unlock);
  `the_views_fade_and_the_block_glides`, `frames_of_a_change_draw_only_what_changed`
  (frames drawn only in their damage equal whole frames, both ways),
  `a_question_opens_on_cancel` (sash-shell); `an_inert_widget_is_drawn_and_nothing_else`
  and `a_fade_blends_a_whole_subtree` (sash-ui); in
  `mod_l_locks_and_only_the_password_unlocks` the waking key held 900 ms is not typed
  (it fails without `stop_repeat`) and Backspace held empties the field.
- The GPU test `gpu_lock_shows_nothing_of_the_session` hung: it stepped the server a
  fixed 30 times and then joined a client that still needed the server (a race in the
  test, not in sash-wm). It now steps until the client is done.
- `motion_area` (the lock screen's extra damage for its glass and shadows) is a
  safeguard: the frames test passes without it, because what the tree marks already
  covers those frames.
- Frames halfway: docs/screenshots/lock-waking-x1.png and
  docs/screenshots/lock-going-idle-x1.png.


## The media card on the lock screen (2026-12-14)

docs/media-investigation.md, accepted ("yes on all"); the rules are in CLAUDE.md, "The
media card". The owner's mockup 18, sent again, has a media card under the notification
cards: art, title, artist, the player's icon, a progress bar, and previous, play/pause,
next. Built:
- **The watcher** (sash-shell/src/system/media.rs): MPRIS 2 on the session bus through
  the existing zbus, started only in sash-shell's main (`with_media`).
  - Players are found at start (ListNames, so a shell restarted while locked finds them)
    and followed through NameOwnerChanged, PropertiesChanged and Seeked.
  - Shown: the player playing (the latest to start), else the paused one that played
    last; Stopped or none, no card. Calls only PlayPause, Previous and Next, only when
    the player says it can.
  - The readers never block (a full queue drops a signal and the worker reads everything
    again). The flood test found the deadlock the blocking version had: zbus's reader
    waited on a full match-rule queue while the worker waited for a reply only that
    reader could deliver.
  - Limits: 16 players; a snapshot to the UI at most every 77 ms; art 8 MiB and 1024 px a
    side (the notifications' image cap), kept at 220 px.
- **The card** (sash-shell/src/lockscreen.rs): values in docs/design.md; changed in
  place, rebuilt only for another track or player (the focus kept on the same button).
  The time moves once a second only while locked and playing.
- **Clicks on the card** (owner, 2026-12-14): a click on the media card works it in the
  idle view too, without bringing up the password view; keys and other clicks do.
- **Short screens** (PROPOSAL, found while testing at 1280 x 800): the notification cards
  go first, then the media card, so the password view always fits.
- **sash-ui:** `Ui::set_name`; `wallpaper::cover_bytes` (PNG or JPEG by their first bytes,
  a side cap) and `cover_pixels`.
- **Tabler:** 4 filled player glyphs (64 in all), unmodified from the 3.50.0 npm package
  (sha1 checked). They are filled, not the 2 px stroke of the others (the mockup draws
  them filled); the glyph test checks either.
- **The glass** of the cards, the field and the round buttons is now rgba(21, 25, 28,
  0.5) over blur 34, edge white 14% (owner).
- **Also, owner's answers after L2:** no key maximizes a tiled window; a maximized tiled
  window moves focus on mod+arrows like any tiled window (the window focused may be
  hidden under the maximized one); the password view and the CLAUDE.md lock section are
  accepted. Open: mod+arrows on a floating window (the answer "nothing" is read as
  "leave it as built" until the owner says otherwise).

## Software online: ratings, reviews and screenshots (2026-12-14)

The owner's answers to docs/software-online-investigation.md: the network is fine as
long as all of it can be turned off; the setting starts on; HTTP through crates (not
curl); serde_json; screenshots on other hosts skipped; CLAUDE.md "Software" now says
Software may use the network when it enhances the experience, provided it can be
turned off completely in Settings.

- **The setting** `software.online` (on, off; default on), on the closed list. sash-wm
  only keeps it (settings.rs, 26 keys). Settings > Privacy has a "Software" group with
  the switch; turning it off also deletes Software's cache
  (`$XDG_CACHE_HOME/sash/software`, sash-ui's `session_software_cache`). Software
  fetches only after its settings arrive and say `on`: started as an ordinary client
  (no settings) it fetches nothing. Said `off` (also at start) it stops its worker,
  drops everything fetched, ignores late answers and deletes the cache; the worker
  deletes it again when it stops, and never writes after being stopped.
- **The worker** (sash-software/src/online.rs): its own thread (a slow picture never
  holds up an install). ureq 3.6 with rustls 0.23 (the ring provider) and the system's
  certificates through rustls-native-certs (no bundled roots: webpki-roots and
  rustls-platform-verifier pull in CDLA-Permissive-2.0, which deny.toml does not
  allow); HTTPS only, no redirects, 20 s per request, a generic user agent
  (`sash-software`), the proxy from the environment as ureq reads it. Caps: the
  ratings file 8 MiB (2 MB today), a reviews answer 256 KiB, a screenshot 4 MiB and
  1600 px a side; 100 000 rated apps, 5 reviews. The ratings file is fetched at most
  once a day (the old one is used when the service is down); each reviews request has
  a new random 40-hex id. The cache: 0700, files 0600 through a temporary file and a
  rename, screenshots named by a hash of their link, least recently used deleted past
  64 MiB, only pictures that decode are kept, reviews never on disk.
- **The catalogue** keeps, per app, its `<id>` (the ratings are keyed by it; tried
  before the install id and `<id>.desktop`) and up to 6 screenshot links: per
  screenshot the widest thumbnail up to 1248, only on `https://dl.flathub.org/`, the
  default first.
- **The window**: the rating on Discover's cards (in place of "Verified") and in list
  rows; on the app page the Rating fact, the screenshots row, the ratings card with a
  "Read 3 reviews" button where the mockup has "Write a review", a large screenshot
  view and a reviews view (both PROPOSAL); on a short window the screenshots shrink to
  144 high, then give way to a compact card with a "3 screenshots" button
  (docs/design.md, "SOFTWARE", "Online"). The star colour is a new token in sash-theme
  (`star`: dark #E8B04B, light #9A6700 PROPOSAL; 3:1 on page and raised in both,
  tested); Tabler's filled star joins the icon set (65 icons). sash-ui gains
  `wallpaper::decode_bytes`, `wallpaper::contain_pixels` and `desktop::cache_home`;
  sash-text gains `ClientText::suffixed`.
- **New crates in Cargo.lock** (sash-software only; licences checked by cargo deny):
  ureq 3.6.0, ureq-proto 0.7.2, rustls 0.23.49, rustls-webpki 0.103.17,
  rustls-pki-types 1.16.0, rustls-native-certs 0.8.5, openssl-probe 0.2.2, ring
  0.17.14 (builds C and assembly with cc), untrusted 0.9.0, subtle 2.6.1, zeroize
  1.9.2, serde_json 1.0.157, zmij 1.0.23, itoa 1.0.19, http 1.6.0, httparse 1.10.1,
  base64 0.23.1, utf8-zero 0.8.1, a second getrandom (0.2.17). Listed in Cargo.lock
  but never built on Linux: core-foundation, security-framework(-sys), schannel, wasi.
  MSRV at most 1.85 (ureq, zeroize); the toolchain is newer.
- **Known**: rustls 0.23.48 marks ring's provider deprecated (no post-quantum key
  exchange); the only other provider, aws-lc-rs, needs cmake and carries the OpenSSL
  licence, so ring stays (the warning is allowed with a comment). Not tested
  automatically: TLS itself (the stand-in server is plain HTTP on 127.0.0.1); checked
  once by hand through the built code: the ratings file (10 803 apps, 0.4 s) and a
  Flathub screenshot (224 x 363) fetched and decoded, a link on another host refused.
  Right-to-left review text is drawn without the bidi algorithm (as everywhere).
- **Tests**: online.rs (a stand-in HTTP server: hostile JSON, caps, no redirects, the
  cache's modes and eviction, a new id per reviews request, turning it off mid-request
  deletes the cache); the window (nothing before the settings say on, off deletes the
  cache and drops everything, goldens dark and light, the large views, the page fits
  36 window sizes from 720 x 480 to 1500 x 1200); Settings (the switch sends the
  setting and deletes the cache); sash-theme (the star's contrast).
- **Found on the owner's machine (same day):** no ratings and no screenshots. sash-ui
  delivers the first settings during its first round trips, before the app's `start`;
  Software saw `on` before it could be woken, did not start its worker, and never
  tried again. Fixed: `start` passes the wake to `connect_online`, which starts the
  worker when the settings already said on; nothing is marked asked without a worker;
  answers are kept for the app shown. Test: `settings_before_the_window_still_start_the_worker`
  (fails without the fix, checked).

## Text Editor X1, as built (2026-12-14)

CLAUDE.md "Text Editor"; docs/text-editor-investigation.md; the values in docs/design.md
("TEXT EDITOR").

- The crate and binary sash-text-editor, shown as "Text Editor". sash-wm starts it from
  /usr/bin/sash-text-editor (Role::TextEditor: Files' small role plus the events of
  sash_text_editor_v1). One process; one window per file (tabs are X2). A path from the
  shell or Files: `sash_text_editor_v1.open(path)`; sash-wm checks only that it is
  absolute and at most 4096 bytes, keeps at most 16 waiting while the editor starts,
  relays them, and never opens, logs or records them (a recorder test with a marker
  path, and a mutation that logs the path fails it).
- The top row is the editor's own (55 px): sash-wm answers its ClientSide request with
  the integrated state (no bar; the outline, rounding, dim and resize zones kept), and
  lets it move, maximize and minimize itself through xdg_toplevel. Other clients'
  minimize requests stay ignored.
- Text: JetBrains Mono 14 px (bundled, OFL; the advance is exactly 8.4 px, ligatures
  keep the cell width and stay on), 23 px lines, a 55 px gutter. Clusters by sash-text's
  `cluster_ends` (swash, flags joined); CJK and emoji take two cells; tabs go to the
  next stop (4, or the file's detected indent).
- Editing: words, smart Home, word moves and deletes, indent and outdent, undo and redo
  grouped by kind (10 000 steps), the clipboard through sash-wm's data device.
- Files: UTF-8 up to 16 MiB; a FIFO, a device, binary (NUL) or invalid UTF-8 is not
  opened (a message says why). Line ends (LF, CRLF), a BOM and the last line end are
  kept. Saving writes a temporary file beside it (0600), sets the old mode (0644 for a
  new file), syncs, renames, syncs the folder; a symbolic link is written through. A
  file changed on disk since it was opened asks before it is overwritten.
- Highlighting: Markdown (with fenced blocks in the other languages), TOML, INI,
  JSON, shell; one state per line, at most 4096 bytes of a line highlighted.
- Find and replace: smart case, at most 10 000 matches, replace all is one undo step.
- Known limits: right-to-left paragraphs (no bidi); no autoscroll while drag-selecting;
  a save by rename gives a hard-linked file its own copy and the owner of whoever saves
  it; no IME.

## Text Editor X2, as built (2026-12-15)

The values and the PROPOSALs in docs/design.md ("TEXT EDITOR", "X2 as built").

- Tabs: each window holds its tabs; one shaper and glyph cache for the whole app. A
  paste lands only in the tab it was asked from (the tab's id travels in the paste's
  tag). Open tabs are not remembered across sessions (owner, 2026-12-15: not wanted).
- The sidebar: the folder tree is read when a folder opens (on the UI thread, capped at
  500 entries a folder, depth 8, 4000 rows) and read again when the sidebar is shown
  again or a file is saved; rows are built only for what fits; the wheel or an arrow
  past the first or last row shown scrolls the section, so the keyboard reaches every
  row (tested). The outline (outline.rs) comes from
  the highlighter's line states, so a `#` in a fence is no heading.
- The minimap and the swatches are drawn by the text's own painter code (view.rs); the
  swatches move the cells after them, and every caret and click position goes through
  the same `vis_cells` and `pos_at` (a round-trip test over swatches, tabs and wide
  characters).
- A question ("Save changes?") stays with its tab: switching and adding tabs refuse
  while one is up; a file from outside calls it off first (tested, with a mutation).
- Many tabs (owner, 2026-12-15): the row scrolls by tabs (the wheel, an arrow at each
  end) and Ctrl+Tab brings the next tab into view. A tab shows a close button while the
  pointer is over it (owner); it sits in the slot every tab keeps, so nothing moves.
- The lock screen's slide (owner, 2026-12-15, "the speed has like a curve"): 233 ms on
  cubic-bezier(0.16, 1, 0.3, 1) both ways (the curve PROPOSAL), in sash-wm (motion.rs
  `lock_ease`, `LOCK_SLIDE`). Tried: the design's ease-out looked like one speed across
  a whole screen; 377 ms was too slow; an ease-in-out felt unresponsive (owner).
- New in sash-ui: the Tabler icon `layout-sidebar` (68 icons now; NOTICE updated); the
  F6 key; `Ctl::detached()` for apps' tests. sash-theme's `code` gains `minimap` and
  `swatch_ring`.
- Fixed (owner, 2026-12-15): starting the editor opened two windows. sash-wm kept the
  shell's "new document" request while the editor started, and the editor opens an
  empty window by itself, so it opened a second one when it bound; a file sent from Files
  during start-up did the same. sash-wm no longer keeps a "new document" (paths are still
  kept), and the editor opens its empty window only when nothing arrived. Test:
  `starting_the_editor_opens_one_window` (the real editor in sash-wm's harness, with and
  without a file; it fails with the old queueing).

- mod+L felt half a second late (owner, 2026-12-15). Measured: the shell's first lock
  picture at 5120 x 1440 takes 33-40 ms (release; `first_picture_time_at_5120x1440`,
  ignored, run by hand); mod+L to the drop starting with the real shell in the harness
  takes 37 ms (`mod_l_starts_the_drop_at_once`, a test now, under 200 ms). Nothing in
  the code waits; the cause is on real hardware only. sash-wm now logs one line per
  lock (info, no data): "lock timing (ms after the key): asked, first picture, drop
  started at" (or "shown without its picture at" when the 500 ms wait ran out).
  Found from the owner's run (2026-12-15, the debug build that tools/stage-c.sh runs):
  "asked 6 ms, first picture 357-369 ms, drop started +0.1 ms". The shell's first
  lock picture was 350 ms in a debug build, 330 ms of it the glass's blurred wallpaper
  (30 of 40 ms in release). Fixed: the shell makes the glass (lockscreen::Glass) on a
  worker thread once the wallpaper is drawn and hands it to each lock screen; the
  first picture is now 21 ms in debug. Tests: the same pixels with it made in advance;
  the real shell has it before the first picture (a mutation that drops it fails).

## Lock screen customization (investigation, 2026-12-15)

docs/lock-screen-customization-investigation.md: presets (wallpaper, widgets) edited
in a new Settings page, a 6 x 1 widget grid under the clock, first widgets (Music,
Calendar, World clock, Battery), new settings keys `lock.preset` and
`lock.preset.1`-`8`. The owner's answers (2026-12-15) are in the investigation and
CLAUDE.md: as many widgets as fit, the row where the media card was, sizes 1 to 3 x 1, a
new preset empty, Weather added but able to be turned off (K4, provider reported
first), the clock's style later, switching only in Settings, the keys approved; no
account name and the avatar bottom left.

K1 as built:
- sash-wm: `lock.preset` (1 to 8, default 1) and `lock.preset.1` to `8` on the closed
  list (KEYS 35). A value is empty or `widgets=kind:size:cell,...|desktop=on|off|
  wallpaper=<path>`, fields in that order (the path last, so it may hold any character
  the `wallpaper` key allows), at most 2048 bytes (one settings event stays well under
  a Wayland message's 4096). Widgets: a known kind (only `music` in K1), sizes 1 to 3,
  inside the 6 cells, not overlapping. The default slot 1 is today's lock screen
  (`widgets=music:2:2|desktop=on`). Values are never logged (only the key); a recorder
  test puts a marker in preset paths, valid and refused.
- sash-shell: `lock_presets` reads and writes the form (a sash-wm test proves the two
  readers agree). The lock screen draws the preset's widgets in the row (182 x 156
  cells, 13 apart), Music at 1, 2 or 3 x 1; the name is gone (also from `Shown`), the
  avatar is in the bottom left corner. A preset's own picture is decoded and its glass
  made on the "lock-glass" worker when settings arrive (locking never waits; the test
  locks right after and finds the glass ready); a picture that does not load shows the
  desktop's. A narrow screen drops widgets from the right (PROPOSAL).
- Settings: a Lock screen page (Personal, after Appearance): live previews drawn by
  `sash_shell::lockscreen::preview` (synchronously, as the wallpaper thumbnails are,
  cached per size; the editor's with the 6-cell grid), Use, Customize, New (empty),
  Delete with Undo; the editor with the picture (found pictures and the gallery), "Also
  the desktop wallpaper" (the desktop's `wallpaper` follows when the preset is used or
  its picture changes while in use) and the widgets (add, size, move, remove).
- Known limits: one music widget per preset (there is one player); K1 has no other
  widget kinds, so the row shows at most one widget until K2; a preset's picture is
  checked by sash-wm only as a path (Settings offers only found pictures); previews are
  drawn on Settings' thread, cached per size (measured, `preview_time`, stand-in
  wallpaper, median of 11: release 2.2 ms for 182 x 89 and 3.7 ms for the editor's
  779 x 233; debug 5.4 and 14.1 ms; a picture's decode comes on top, as for the
  wallpaper thumbnails).

K2 as built (the Calendar and World clock widgets):
- The format: kinds `calendar` and `clock`; a clock may carry its cities as a fourth
  part, `clock:2:0:Europe/London;Asia/Tokyo` (1 to 3 zone names joined by `;`, each
  1 to 64 bytes of `[A-Za-z0-9_+-/]`, no "..", no empty part; sash-wm checks the
  syntax and never opens a zone). Only the clock may carry a fourth part. Every kind
  is one per preset. A clock with no cities shows London, New York and Tokyo.
- sash-ui `zone`: reads tzdata's compiled zone files from /usr/share/zoneinfo
  (TZif, RFC 8536; the version 2 64-bit data) and the POSIX rule at their end for
  times after the last change listed (Mm.w.d, Jn and n days, times with signs and
  minutes, quoted names, the southern hemisphere's summer over the new year); a name
  checked before it is joined to the directory, files over 256 KiB or malformed give
  nothing (a flipped-byte and truncation test), 32 zones cached per thread. No crate;
  the C library is not asked (changing TZ at run time is not thread safe). The local
  zone's offset comes from `localtime_r`'s `tm_gmtoff` (`clock::local_offset`).
- The lock screen: the calendar and the world clock in the widget row. The clock's
  times and notes change in place each minute with the lock screen's clock (the same
  labels, so the music buttons keep focus); a new day builds the row again. Neither
  shows when the time is not known.
- Settings: Calendar and World clock in "Add a widget"; the clock's cities (Change,
  Remove, Add a city) and a city chooser (regions, then a page of cities) from
  tzdata's zone.tab (a zone per country, so Copenhagen and Oslo are there) and
  zone1970.tab, merged, plus UTC; tests give their own list.
- Known limits: no first weekday from the locale (Monday, as the dock's calendar);
  city names are tzdata's (English, the zone's main city: "Kolkata", not
  "Mumbai"); no search in the chooser (America has about 140 cities over 6 pages);
  the clocks follow the minute as the lock screen's own clock does.
- Checked: every zone in zone.tab and zone1970.tab (419, with Lord Howe, Dublin,
  Jerusalem, Nuuk and Chatham) at five dates from 1990 to 2040 gives the offset
  Python's zoneinfo gives (2095 offsets; the 2040 ones through the closing rule;
  `zone::against_python`, run by hand). The row is built in one layout batch (a
  3 x 1 calendar is about 200 nodes: 25 ms laid out per node, 0.6 ms batched).
- Measured (release, stand-in wallpaper): building the lock screen at 5120 x 1440
  2.7 ms with music, 6.0 ms with a calendar 3 x 1 and a clock 3 x 1; its first draw
  with the glass made in advance 10.8 ms and 15.3 ms; a later draw 2.8 and 4.8 ms;
  the Settings previews (median of 11) 1.7 and 3.0 ms with music, 2.7 and 4.1 ms
  with the full row (182 x 89 and 779 x 233).
- Runtime: tzdata (/usr/share/zoneinfo; Debian's tzdata package, Priority required)
  for the world clock; without it the cities show "Not known here". The .deb notes
  list it when packaging resumes.
- Settings' previews show the widgets at the real time (the large clock is the
  test's fixed one), so no golden draws a calendar or a clock.

## Media keys (owner, 2026-12-15)

The owner asked for the keyboard's media keys ("volume, mute, next, previous etc").
As built:
- sash-wm: ten rows of the keybind table with the modifier set "any" (they act
  whatever is held): XF86AudioRaiseVolume, XF86AudioLowerVolume, XF86AudioMute,
  XF86AudioMicMute, XF86AudioPlay and XF86AudioPause (both play or pause),
  XF86AudioNext, XF86AudioPrev, XF86MonBrightnessUp, XF86MonBrightnessDown. Global
  (they work while the launcher holds the keyboard), they move no focus and close no
  popup, and the key reaches no client. sash-wm sends sash_shell_v1.media_key
  (version 6); nothing happens without a shell. While locked they do nothing, like
  every keybind (the lock screen ignores them too).
- sash-shell: volume and brightness through the system worker, 5% a press (the
  sliders' step): wpctl's own relative step `set-volume -l 1.0 @DEFAULT_AUDIO_SINK@
  5%+` and `set-mute ... toggle`, so presses never race a read; queued presses add up
  (two mute presses cancel). Every volume key unmutes (the mockup 23); volume stops at
  100%, brightness at the bar's 5%. Play or pause, next and previous go to the player the lock screen
  follows (MPRIS), when it can do them.
- Known limits: a held key acts once (sash-wm's keybinds do not repeat);
  XF86AudioStop and keyboard backlight keys are not bound; no media keys while locked
  (a CLAUDE.md rule; the owner may want volume and playback there).

## The volume and brightness indicator (owner, 2026-12-15, mockup 23)

Built to the mockup (docs/design.md, "VOLUME AND BRIGHTNESS INDICATOR"):
- sash-shell's osd module: a top-layer surface 377 x 63 (the card and its 8 px rise),
  anchored to the bottom, exclusive zone -1 so it is centred on the screen; its card
  118 above the bottom edge with a bottom dock (8 above the dock's 110), 34 with a
  side dock; keyboard none. Blur behind the card.
- A volume, mute or brightness key asks the worker for the change; the indicator
  shows the level the worker reads back (never a guess). Mic mute and playback keys
  show none. None while quick settings is open (its slider moves), none when the
  level is unavailable, none while locked (it is closed when the lock starts).
- It comes in fading and rising 8 px in 120 ms, stays 1.5 s after the last change,
  fades out in 200 ms; with Animations off it appears and leaves at once. Idle: no
  frames. A change of theme or dock side closes it (the next key makes it again).
- A scroll on the bar steps the level by 5% (up louder); a press or drag sets it,
  measured from the 40 px least fill. sash-ui's level bar gained the indicator's look
  (BarLook: its track, the 40 px floor, the muted fill); quick settings' bar is
  unchanged. Ui::set_name now names sliders and toggles too.
- Differences from the mockup (for the owner):
  - Saturation: the compositor's blur has one saturation (110%, the dock's); the
    mockup says 135%.
  - No outer shadow (no surface draws shadows yet).
  - The value has no tabular figures (sash-text has no OpenType features).
  - At 0 the glyph is Tabler's one-wave speaker (Tabler has no speaker without
    waves; another icon set is not mixed in).
  - The light theme's text is the theme's #1B2126 at the text alpha, not the mockup's
    rgba(18, 22, 26, 0.92).
  - The whole card takes pointer input (sash-ui has no input regions yet); a click on
    the glass does nothing.
  - "1 with Shift held" and "knob 2 per notch": not built. The key event carries no
    modifiers, and a volume knob sends the same keys as volume buttons.
  - "Lock screen: same OSD, same place": not built; every keybind is off while
    locked (a CLAUDE.md rule only the owner changes).
- Tests: goldens of every state in the mockup (dark: 62, 18, 0, 100, muted, brightness
  80; light: 62, muted) and 62 dark at scales 1.5 and 2; fake-time tests of coming
  in, staying, leaving and coming back while fading; Animations off; muted; the
  scroll and drag; where it sits.

## Glass settings and app icons (owner, 2026-12-15)

- Transparency: the closed list's "transparency" built as the key `transparency`
  (low, medium, high; default medium), validated by sash-wm and sent to every
  client. sash-theme's Transparency gives the tint's alpha (82, 62, 42); sash-wm
  tints the glass windows' bars with it, sash-ui every glass panel
  (`theme::apply_transparency`, process-wide like the font size), the shell its
  volume indicator. A change redraws every glass surface.
- Blur strength: three choices (Soft 34, Medium 55, Strong 89) instead of the
  five-stop slider. sash-wm still accepts the old 13 and 21, so a value saved before
  stays valid; Settings then shows the number until a choice is made.
- The two are Choice rows (the picker of Dock position), Transparency under Blur
  strength. The blur names are not Light and Dark: "Light" is the theme card's name.
- App icons: the owner's four SVGs for Files, Software, Text Editor and Settings in
  sash-ui/icons/apps (AppIcon, full colour, drawn through the SVG caps, each size
  kept). The dock and the launcher use them; the launcher's footer glyphs (Files,
  Settings) stay chrome glyphs. Treated as Sash's own work (Apache-2.0), not listed
  in NOTICE: for the owner to confirm. Five icons of the zip (terminal, calendar,
  calculator, photos, system monitor) have no Sash app and are not bundled.

## Quick settings to mockup 11c (owner, 2026-12-15)

- Layout: sash_shell_v1 version 7 adds set_layout (tile all or float all on the
  monitor, as the keybinds; the shell's monitor is the one output) and the layout
  event (after the bind and on every change: floating when every window that can
  tile floats; with none, the last set_layout, else the default mode). The default
  mode stays in Settings; the shell changes no setting for it.
- The apps' volumes: wpctl's streams while the list is open (WatchStreams), newest
  first, six rows, more scroll inside (wheel or buttons: every mouse action has a
  key). A click on an app's icon mutes it (SetStreamMute). Icons: the app whose
  name, desktop id or StartupWMClass is the stream's name (case ignored), else a
  generic glyph. Replies are held still for LEVEL_HOLD after a change.
- Now playing: the lock screen's MPRIS state (the same Media), the card only while a
  player is shown; its buttons call the player.

## Gallery, as built (owner, 2026-12-15, mockup 25)

- The crate and binary sash-gallery, shown as "Gallery": the library (a timeline of
  ~/Pictures and ~/Videos by day, newest first, justified rows, five thumbnail sizes,
  a month scrubber, Favourites, the watched folders and their folders, search by name,
  folder or date, Select with "Add to Favourites"), the viewer (fit, zoom and pan, the
  strip, the details pane with the camera's details and a brightness histogram, Set as
  wallpaper) and the editor (crop with Free, Original, 1:1, 3:2 and 16:9, quarter
  turns, a mirror, straighten in half degrees to 20 either way, exposure, contrast,
  highlights, shadows, saturation and warmth; saved as a copy). Values: docs/design.md
  "GALLERY".
- Started by sash-wm like Software: /usr/bin/sash-gallery on the fixed list, Files'
  role (read the settings, ask for blur), one instance; the shell asks through
  sash_shell_v1 version 8's `start_gallery`. The role may also set exactly one
  setting, `wallpaper` (docs/trust.md; tested). Started any other way (the .desktop
  entry's `sash-gallery %f`) it is an ordinary client: the default dark theme, no
  blur, "Set as wallpaper" unavailable.
- Opening from Files and the launcher's recent files: relayed through sash-wm as the
  Text Editor's are (sash_gallery_v1: `open(path)` from the shell and Files only, an
  absolute path of at most 4096 bytes, at most 16 waiting while Gallery starts; the
  event goes to Gallery only). Files sends a picture or a video when Gallery is the
  default app for its type; the built-in desktop entry claims image/jpeg, image/png and
  the video types the library lists (since 2026-12-16; video/vnd.avi added
  2026-12-20). A picture or video opened this way shows with its folder's other
  pictures and videos around it.
- The index runs on a thread (no indexer process): caps of depth 8, 400 000 entries
  and 100 000 items; links are never followed (the watched folder itself may be one),
  hidden files and folders are skipped, only regular files are opened (O_NONBLOCK,
  then checked). A picture's date is the camera's (EXIF DateTimeOriginal, else
  DateTimeDigitized, else DateTime) or the file's modification time.
- Decoding: PNG and JPEG through sash-ui's wallpaper decoder (png, zune-jpeg), told
  apart by their first bytes, with caps: 64 MiB a file, 16 384 a side and 64
  megapixels, checked on the header before anything is decoded. EXIF through
  kamadak-exif (approved), the orientation applied everywhere (thumbnails, the viewer,
  the editor and the saved copy). Thumbnails (640 on the longer side) and the viewer's
  picture (5120) are decoded on two threads, newest request first; thumbnails are
  kept in memory only (192 MiB, least recently used out); nothing is cached on disk,
  so ~/.cache/sash/gallery is not made.
- What is kept (PROPOSAL, for the owner): the favourites, as paths, in
  ~/.local/state/sash/gallery (the directory 0700, the file 0600, written through a
  temporary file and a rename), as Files keeps its view.
- Licence stops (the owner's instruction: stop and report, never widen deny.toml):
  - Video (gstreamer-rs, approved): every gstreamer `-sys` crate builds through
    system-deps, whose cfg-expr needs its `targets` feature, which pulls target-lexicon
    "Apache-2.0 WITH LLVM-exception". Lifted: the owner allowed that licence in
    deny.toml on 2026-12-17 (for pipewire's system-deps); video is built since
    2026-12-20 ("Gallery video, as built", below).
  - jpeg-encoder (approved): "(MIT OR Apache-2.0) AND IJG" from 0.6.1; 0.6.0 says MIT
    OR Apache-2.0 but already carries the IJG-derived DCT, so pinning it would only hide
    the licence. Not used: copies are saved as PNG ("<name> (edited).png", then
    "(edited 2)" and on; created with create_new, so nothing is ever overwritten). For
    the owner: allow IJG, or keep PNG copies.
- Known limits: video as in "Gallery video, as built" (below); no folder picker, so only ~/Pictures and
  ~/Videos are watched (no "Add a folder"); no live watching (a new picture shows at
  the next start, or after a copy is saved); no share, no delete, no
  "Replace the original" (the mockup's menu); XDG user folders (localised Pictures
  names) are not read; the timeline scrolls by rows, not pixels; tiles beyond the page
  are not in the tab order until scrolled to; HEIC, WebP, RAW and GIF are not listed;
  the light theme's stage and plate colours are a PROPOSAL.
  calculator, photos, system monitor) have no Sash app and are not bundled. (The
  system monitor's was added with System monitor, below.)


## Gallery video, as built (owner, 2026-12-20)

- The owner asked for videos to open in Gallery. GStreamer through gstreamer-rs (approved
  2026-12-15; the licence stop lifted 2026-12-17): gstreamer 0.25.4, gstreamer-app
  0.25.2 and gstreamer-video 0.25.4 (MIT OR Apache-2.0; the GStreamer libraries LGPL,
  linked dynamically), default features off and no `v1_*` feature, so they build
  against GStreamer 1.14 and up (trixie ships 1.26; the host has 1.28). New crates in
  Cargo.lock, all in sash-gallery's tree only: gstreamer, gstreamer-sys, gstreamer-app,
  gstreamer-app-sys, gstreamer-base, gstreamer-base-sys, gstreamer-video,
  gstreamer-video-sys, glib, glib-sys, glib-macros, gobject-sys, gio-sys, system-deps
  9.0.1 (beside pipewire's 7.0.8), atomic_refcell, futures-channel, futures-executor,
  futures-sink, itertools 0.15, kstring, muldiv, num-integer, num-rational,
  option-operations, pastey 0.2. sash-wm's tree is unchanged (tools/check-deps.sh).
  The trixie apt lists (tools/vm/build-iso.sh, tools/text-goldens.sh) gain
  libgstreamer1.0-dev and libgstreamer-plugins-base1.0-dev; at run time
  gstreamer1.0-plugins-base and -good (and -bad or -libav for more codecs) when the .deb
  returns.
- sash-gallery/src/video.rs: GStreamer starts once, lazily (the first video opened or
  length read), quietly: GLib's default log handler drops everything, GStreamer's default
  log function is removed (so GST_DEBUG in the environment prints nothing; Gallery
  never sets it), and every element factory of the demuxer kind whose class says
  "Adaptive" (HLS, DASH, MSS: they fetch from the network) gets rank none in the
  process. A guard on each pipeline (deep-element-added) stops it if an adaptive
  demuxer or any URI source other than filesrc turns up anyway.
- One playbin per open video: the URI is `file://` made from the absolute path by GLib
  (nothing else, never http); flags video+audio+soft-volume+native-video (no playbin
  conversion; text added 2026-12-20, "Gallery tracks, subtitles, thumbnails and
  details"); the video sink is a bin videoconvert ! videoflip
  (video-direction auto: a phone's rotation tag) ! videoscale ! capsfilter (RGBA,
  pixel-aspect-ratio 1/1, and once the video's size is known, the size the stage shows
  it at in device pixels) ! appsink (max-buffers 1, drop, sync, qos). New samples and
  prerolls are copied into a packed frame on GStreamer's thread (frames over 8192 a side
  dropped) and put in a newest-wins slot (`Latest`): at most one waits, so at most three
  frames exist (being made, waiting, shown); a replaced one is counted as dropped.
  Audio: autoaudiosink. The bus is read on a "gallery-video" thread (timed pops of
  100 ms, ending when the player is dropped) that turns messages into notes (ready,
  playing, paused, ended, trouble) and wakes the loop; frames wake it too.
- The window: a video plays when opened (PROPOSAL); a frame arriving repaints only the
  stage (nothing is built, except when the first frame tells the video's size); the
  elapsed time and the seek bar follow on a 250 ms timer set only while playing, and
  change in place; paused, nothing is drawn (idle 0 frames). A stage of another size
  asks GStreamer for frames of that size (a paused video is sought to where it is to be
  drawn again); a frame within 2 px of the shown size is drawn as it is, another is
  scaled once. The controls, keys and full screen: docs/design.md "GALLERY", Video. Full
  screen goes through sash-ui's new `Ctl::set_fullscreen` (xdg set_fullscreen);
  `WindowLook::fullscreen` tells the app when the compositor ends it. The volume and mute
  last for the session; leaving a video (another item, the library, closing) drops its
  player (set to Null).
- Errors: a bus error of the stream kinds (codec or type not found, wrong type, format,
  demux, decode) or core missing-plugin, and a missing-plugin element message, say "This
  video's format can't be played"; anything else "This video couldn't be played". The
  messages and debug texts (which can hold the path) are never read or printed.
- Lengths for the library's badges: one "gallery-lengths" thread prerolls a video with
  fakesinks (playbin, the same guard) and asks its duration, 3 s at most each; newest
  request first, 256 waiting at most (the oldest dropped), 4096 a run (PROPOSAL); kept
  in memory only.
- Tests: video.rs unit tests (times, seek maths, the controls' state, the newest-frame
  slot from four threads, file URIs); tests/video.rs: a 3 s 320 x 240 video made at test
  time (videotestsrc ! vp8enc ! webmmux, else jpegenc with matroskamux or avimux,
  skipped with the missing elements named) plays: the first frame at its own size while
  paused, its length, frames at the fitted size, a seek while paused, no frames while
  paused, the end; a file of noise says Format; Gallery's window plays it from a path
  with its folder around it, Space pauses and plays, the end, a broken neighbour says
  so; the leak test runs a child with GST_DEBUG=filesrc:6,playbin:6,... set and a marker
  in the file names (a played video, a broken one, lengths, the window) and finds the
  marker in none of its output, while a second child that starts GStreamer plainly does
  show it. tests/window.rs: the controls named and driven by keys and clicks (Space,
  Left and Right, M, the volume's own keys, Home on the seek bar, F and Escape), goldens
  video-dark-x1, video-light-x1, video-trouble-dark-x1 and library-video-badge-dark-x1
  (looked at), and every size of the fit check with a video and in full screen.
- For the owner (not verifiable here): real codecs on their machine (H.264 and HEVC from
  a phone need gstreamer1.0-libav or the bad plugins' decoders; nvcodec's are plugged
  when they rank highest, giving software frames through videoconvert), sound through
  their audio setup, the frame rate of 4K video at 5120 x 1440, and the full screen
  request with sash-wm.
- Known limits: no speed chip (the mockup's "1x"), no deinterlacing, frames are
  copied through system memory (no dmabuf or GL path), the controls' glass blur and the
  knob's shadow are left out, a stream that changes size keeps the first size's
  proportions until it is opened again.

## Gallery tracks, subtitles, thumbnails and details (owner, 2026-12-20), as built

- The owner asked to switch between audio tracks and subtitles, for video thumbnails and
  for a more comprehensive side panel. No new crate: zbus (already in the tree through
  sash-ui, the same pinned version and features) becomes a direct dependency of
  sash-gallery for Show in Files.
- Tracks (sash-gallery/src/video.rs `Info`, `Track`): what a ready playbin holds, read
  from its stream tags (`get-audio-tags`, `get-text-tags`, `get-video-tags`) and caps:
  per audio track its language (the ISO code and its English name), title, codec,
  channels and rate; per subtitle stream its language and title; the video's codec,
  frame rate, bit rate and container. Tag text is client text: control characters
  out, at most 128 bytes, never logged. GStreamer has no "forced" flag; a subtitle
  stream whose title says "forced" counts as forced.
- Switching: `set_audio_track` and `set_text_track` set playbin's current-audio and
  current-text. playbin refuses a switch while paused and just after it starts playing
  (found with GStreamer 1.28: the property keeps its old value), so the choice is kept
  and set again whenever the app looks (`notes`, `audio_track`) until playbin has it.
  A subtitle stream turned on is followed by an exact seek to where the video is, once
  playbin takes it, so the cue showing now is sent again. Off and a subtitle file leave
  playbin's stream as it is (it picks the first by default), so its cues keep being
  gathered and turning it on shows the cue of the moment at once. The text sink is an appsink
  (text/x-raw, unsynced); its samples become cues at their stream time (at most 256
  kept, `subtitles::MAX_LIVE`), and the window shows the one for the position. The
  choices last for the session, per video path, in memory only.
- Subtitle files (sash-gallery/src/subtitles.rs): files in the video's folder whose
  names start with its stem and end in .srt, .vtt, .ass or .ssa ("clip.srt",
  "clip.en.srt"; the tag after the stem names the language), at most 16, from a listing
  of at most 4096 entries, regular files only (links skipped); never fetched. Read
  only when chosen: at most 4 MiB, 20 000 cues, 1024 bytes and 4 lines a cue; UTF-8,
  UTF-16 with a byte order mark, else Latin-1; parsed by hand (SubRip, WebVTT, and
  SubStation's Dialogue lines with their override blocks taken out); tags such as <b>
  and {\an8} are removed and the text shows plain. A hostile file gives fewer cues,
  never a panic. Cue text is the user's data: never logged or recorded.
- Thumbnails: the probe thread (renamed from the lengths thread, still
  "gallery-lengths") prerolls a video once with fakesinks and a thumbnail appsink, reads
  its length and what it holds, seeks to about a tenth in and takes that frame at the
  thumbnail size (at most `thumbs::THUMB_SIDE` a side), with the 3 s cap each; it goes
  into the picture thumbnails' cache (the same byte budget, memory only). The library's
  tiles and the strip show it with the badge and film glyph kept; a video GStreamer
  cannot read keeps the plate. A thumbnail evicted from the cache is made again when
  the tile is drawn.
- The details pane: sections (docs/design.md "GALLERY", the details pane), filled from
  the file system (created and modified times), the EXIF reader (sash-gallery/src/meta.rs
  gains the camera's make and model, lens, flash, white balance, software, colour space
  and GPS position and altitude) and the video's Info. GPS is shown as text only,
  marked as personal data, never logged, recorded or fetched as a map. Show in Files
  calls org.freedesktop.FileManager1.ShowItems on the session bus (a "gallery-show"
  thread, zbus blocking) with the file's escaped file:// URI and an xdg-activation token
  asked for with the press; with no bus it does nothing.
- Tests: subtitles.rs unit tests (SubRip, WebVTT, SubStation, markup out, UTF-16 and
  Latin-1, a huge file refused, hostile timings and binary noise, the caps, cue timing
  and which cue shows); meta.rs tests over a synthetic EXIF block (camera, lens, flash,
  white balance, colour space, GPS); tests/video.rs makes a Matroska file at test time
  with two audio tracks (English; Danish titled "Director's commentary") and an English
  subtitle stream: the probe lists them and gives a thumbnail of the right proportions,
  a player switches to the second track while playing, the cues arrive at their times
  with markup out, subtitles turned on mid-play get the current cue, and the window's
  pickers drive the player; the leak child also plays a video whose track title and
  cue hold the marker; tests/window.rs: goldens details-dark-x1, details-light-x1,
  details-end-dark-x1, library-video-thumb-dark-x1, video-details-dark-x1,
  video-subtitles-menu-dark-x1, video-subtitles-menu-light-x1 and video-cue-dark-x1
  (looked at), Show in Files by keyboard, the narrow controls keeping the seek bar.
- For the owner (not verifiable here): real files' tracks (MKV and MP4 from their own
  library), switching with sound through their speakers, Show in Files through the
  real shell and Files.
- Known limits: subtitle styling and positions are left out; bitmap subtitles (DVD and
  Blu-ray PGS) are not shown (only text streams reach the text sink); a subtitle file
  is only found next to the video with the same stem; the audio chip shows a language
  code only when the file has one.

## Videos open in Gallery (owner, 2026-12-20), as built

- The owner double-clicked a video in Files and on the desktop and it did not open in
  Gallery. Found: (1) a .mkv file's type is video/matroska (shared-mime-info 2.4), while
  Gallery's entry and the owner's mimeapps.list said video/x-matroska (an alias), so
  no default matched; (2) an open Files window kept the app list it read at its start,
  so Gallery's entry (or a new default) was never seen; (3) Gallery's `open_path` did
  nothing for a file whose extension it did not list.
- Fixed: `recent_files::default_app` matches a type by its aliases too
  (`mime_names`: a built-in list plus /usr/share/mime/aliases, read once, capped); a
  video/* type with no default and no entry listing it goes to Gallery when it is
  installed; an explicit mimeapps choice of another player still wins. Gallery's entry
  lists more video types (video/matroska, mpeg, ogg, 3gpp, 3gpp2, mp2t, x-flv,
  x-ms-wmv, x-ms-asf, application/vnd.ms-asf, video/x-ogm+ogg, video/dv). Gallery
  knows 20 video extensions (mp4, m4v, mkv, webm, mov, avi, mpg, mpeg, m2v, vob, ogv,
  3gp, 3g2, ts, m2ts, mts, flv, wmv, asf, divx) and `library::opened` shows any regular
  file it is given (through a link under the name it was opened by; an unknown one as a
  video the viewer says it cannot play). Files reads the app list again when it is more
  than 5 s old. The desktop's routing (Text Editor, Gallery, Files, built in, launch)
  is one function with tests.
- Tests: sash-ui `videos_open_in_gallery_unless_a_list_says_otherwise`, sash-files
  `videos_open_in_gallery` (mp4, mkv and flv through sash-wm's Gallery route), sash-shell
  `a_video_on_the_desktop_opens_in_gallery`, sash-gallery
  `a_file_opened_from_elsewhere_is_shown`; stand-in files and lists only.

## System monitor, as built (owner, 2026-12-15, mockups 26 to 28)

- The crate and binary sash-system-monitor, shown as "System monitor", with the owner's
  icon (sash-ui/icons/apps/system-monitor.svg). sash-wm starts /usr/bin/sash-system-monitor
  (Program::SystemMonitor) with Files' small role plus sash_system_monitor_v1; one
  instance. The shell asks for it with `start_system_monitor` (sash_shell_v1 version 9);
  the dock and launcher list it when it is installed. Started any other way it is an
  ordinary client (no Not responding, the default theme, no blur).
- Keybind: Ctrl+Shift+Escape (Action::StartSystemMonitor, a global row: it works while
  an exclusive layer surface holds the keyboard, and like every keybind it is off while
  the session is locked). docs/keybinds.md and Settings' list regenerated.
- Not responding: while the monitor is bound, sash-wm pings (xdg_wm_base.ping) every
  client with a mapped toplevel every 2 s; a client whose oldest ping is 5 s unanswered
  is sent as `not_responding(pid, ms)`, then `responding(pid)` when it answers. Process
  ids only, never titles or app ids; a silent client is never disconnected. No binding:
  no timer, nothing pinged. The row shows "Not responding" and the pane offers Keep
  waiting (hides the note for that episode) and Force quit (SIGKILL).
- Readings: /proc (stat, status, statm, io, cmdline, cgroup), /proc/stat, meminfo,
  loadavg, uptime, diskstats, net/dev, pressure/memory, mounts with statvfs, getifaddrs,
  /sys/class/net, /sys/class/drm (gpu_busy_percent, VRAM, hwmon temperature and power,
  connected screens) and DRM fdinfo of the user's own processes (per-app graphics, the
  fds rescanned every 10 readings). NVIDIA: /usr/bin/nvidia-smi on a worker thread every
  2 s (clean environment, 3 s timeout, only its own child killed), only while the window
  is drawn. Every file read is capped at 64 KiB. CPU % = the process's tick delta over
  the machine's total tick delta x 100 (a whole machine is 100%).
- Once a second, only while visible: after a reading that changed the window, the next
  waits until the window was drawn (a frame callback came); a hidden window is not read.
- Rows: apps (a .desktop match by executable, TryExec, StartupWMClass or Flatpak id;
  child processes join their nearest matched ancestor) and background processes with
  friendly names (a fixed table). Only the user's own processes and system services
  (uid < 1000) are listed: "Everyone" is left out (it needs polkit). Search by name (an app's
  name, a friendly name, a program name or a member process's name; never the command
  line); filters All, Apps, Background; sort by CPU, memory, disk, graphics. On the
  other pages, typing a search or choosing a filter opens Processes, and End task is
  disabled (it acts only on a row that is shown).
- Actions only on the user's own processes: End task (SIGTERM), Force quit (SIGKILL),
  Pause and Continue (SIGSTOP and SIGCONT), Priority Low, Normal, High (nice 10, 0, -5;
  High only when RLIMIT_NICE allows it, else disabled). Each action names a process by
  pid and start time and checks both, and the owner, just before it is sent (a reused
  pid is refused); pid 1 and below never. Ending what the desktop needs (sash-wm,
  sash-shell, Xwayland, PipeWire, WirePlumber, systemd, D-Bus, the portal) asks first
  with the mockup's warning (Cancel has the focus).
- Show in Files: through the default file manager (apps.files) with an xdg-activation
  token; Sash's Files opens no path yet, so with only Files installed the button is
  disabled. Copy details: name, pid, user and command on the clipboard (only on that
  click).
- Startup apps: the XDG autostart entries (~/.config/autostart over /etc/xdg/autostart),
  switched through Settings' code (sash_ui::autostart: the user's copy with Hidden=true
  or false, written atomically).
- Process names, command lines, user names, file names and device names are client
  text: never logged or recorded.
- Measured (release, this machine, 138 own processes, NVIDIA): one reading 24 ms wall
  (p95 40 ms, mostly waiting on sysfs and hwmon) and about 7 ms of CPU; a whole-window
  draw at 1500 x 1000 2.0 ms (p95 2.6 ms). In all 260 ms of CPU for 30 readings with
  full redraws: under 1% of one core at one reading a second (the nvidia-smi child not
  counted). The reading runs on the UI thread (a known cost: input waits up to ~40 ms
  once a second).
- Known limits: no "Everyone"; per-process network use is not readable without
  privileges (blank cells, a note on the Network page); NVIDIA gives no per-app
  graphics, and Intel's busy figure needs privileges ("Unavailable"); no SSID or link
  speed (no D-Bus here), no disk health, no "Slows login", no alerts and no force quit
  from the dock; the mockup's menu button is left out (every action has a control or a
  key); no Tabler cpu or memory glyph (existing glyphs reused); the chart grid uses the
  hairline token, not white 7%; the selected row's fill is rounded on all corners;
  resource pages scroll by sections.
- Tests: /proc parsing fixtures (names with spaces and parentheses, kernel threads,
  status, statm, io, stat, meminfo, diskstats, net/dev, Flatpak cgroups, DRM fdinfo);
  CPU % maths on a fake /proc; sorting, grouping and search; the needs-the-desktop
  table; signals and priorities only against children the test spawned; refusal of a
  made-up other user's pid and of a reused pid; the protocol in sash-wm's harness; the
  keybind table; goldens at 1x (processes dark and light, Not responding, CPU, Memory,
  Disks, Graphics, the warning, no match).

## The window switcher, as built (owner, 2026-12-15, mockup 31)

The owner asked for the window switcher on Alt+Tab and for the workspace switcher to
be saved, not built (docs/design.md, "WINDOW SWITCHER" and "WORKSPACE SWITCHER").
Answers: sash-wm draws the live previews into the shell's panel; Super+Tab does
nothing until workspaces.

- sash-wm (src/switcher.rs) owns the switcher: the order (most recently used,
  minimized windows included), the selection, the keys while Alt is held, the 120 ms
  quick tap (a timer; let go before it and nothing is shown) and the commit (restore,
  focus, raise). The old mod+Tab cycle is gone; while the switcher is open, pointer
  focus is held as it was for mod+Tab (M19a), and only modifier keys reach apps.
- sash_shell_v1 version 10: `switcher_window` (identifier, width, height) for each
  window then `switcher_show` (the selected index); `switcher_select`;
  `switcher_hide`. Requests: `set_switcher_previews` (the shell's own layer surface
  and one x, y, w, h quad per window, an empty one for a window scrolled out of
  view), `switcher_point` and `switcher_choose`. A closed window leaves the list at
  once and the shell gets the shorter list.
- sash-shell (src/switcher.rs, src/shell/switcher.rs) draws the panel on the overlay
  layer (zone 0: centred in the usable area, never the keyboard): glass, the items,
  the ring, icons and titles. sash-wm draws each window's surface tree scaled into
  its quad, clipped and rounded (radius 8) by the window mask, just above the
  shell's surface. The previews are live: a window that draws while the switcher
  shows is drawn again.
- With no shell the keys still work (nothing is shown).
- Known: the panel's width cap uses the output's width less the dock's zone at a
  side (a top panel from another client is not counted); a click off the panel is
  swallowed and the switcher stays open; the workspace divider and numbers wait for
  workspaces.

## Calculator, as built (owner, 2026-12-15, mockup 32)

The owner's decisions (2026-12-15): a new crate and binary `sash-calculator`, shown as
"Calculator", started by sash-wm like Gallery and the System monitor; Sash's own bar
(option A, the mode menu inside the window); its own parser and evaluator; History kept
across sessions; unit conversion; currency rates online, all of which can be turned off.

- The crate and binary sash-calculator, with the owner's icon from sash-app-icons.zip
  (sash-ui/icons/apps/calculator.svg, `AppIcon::Calculator`). sash-wm starts
  /usr/bin/sash-calculator (`Program::Calculator`) with Files' small role
  (`Role::Calculator`: it reads the settings and asks for blur, nothing else); one
  instance, a second start brings its window forward. The shell asks with
  `start_calculator` (sash_shell_v1 version 11, no argument; sash-ui's
  `Ctl::start_calculator`, sent only to a version 11 compositor); the dock and the
  launcher list it when it is installed (`Apps::add_calculator`, kept on a rescan).
  Started any other way it is an ordinary client: the default dark theme, no blur, no
  rates. No keybind.
- The setting `calculator.online` (on, off; default on), on sash-wm's closed list
  (sash-wm/src/settings.rs, validated like `software.online`; protocols/sash-settings-v1.xml
  describes it) and in Settings > Privacy under "Calculator" ("Currency rates"). Only
  "on" counts: until the setting arrives nothing is fetched. Off: the worker stops,
  nothing is fetched, Currency is not offered (Convert falls back to Length), and the
  kept rates are deleted, by the Calculator and by Settings (as Software's cache).
- Rates: the European Central Bank's daily euro reference rates
  (https://www.ecb.europa.eu/stats/eurofxref/eurofxref-daily.xml) over HTTPS with ureq
  and rustls exactly as Software (https only, no redirects, 20 s timeout, the system's
  roots), on a worker thread, at most once a day: the file is kept as
  `$XDG_CACHE_HOME/sash/calculator/rates.xml` (else ~/.cache; the folder 0700, the file
  0600, written through a temporary file and a rename) and fetched again only when
  older than 24 hours. Offline with a kept file: it is used; with none: "Offline: no
  rates yet". The window shows "Rates from Fri 6 Nov" (the bank's own date). The file
  is untrusted: roxmltree with no DTD, at most 64 KiB and 1024 nodes, exactly one
  date, at most 64 currencies of three capital letters with a finite positive rate;
  anything else is refused. Currency names are an English table (PROPOSAL); money is
  shown to the cent (PROPOSAL).
- The sum: its own tokenizer and recursive-descent evaluator (src/eval.rs):
  precedence, parentheses (closed at the end by themselves), percent (a share of the
  left side after + and −, else /100), unary minus, a right-associative power,
  postfix ², ³, !, ⁻¹; sin, cos, tan and their inverses in degrees or radians (exact at
  multiples of 90°), ln, log, √, ³√, |x|, π, e, EE; eˣ and 10ˣ put "e^(" and "10^(".
  Results in f64, shown with at most 10 significant digits and no binary noise
  (0.1 + 0.2 = 0.3), thousands separated, 1.5E20 beyond 12 digits. Errors say why
  ("Can't divide by zero", "Not defined for that number", "Too large to show", "The
  sum isn't finished") and keep the sum (C takes the error away, the sum stays to be
  fixed). Limits: 256 tokens, 15 digits a number, 128 nesting levels, factorials up
  to 170.
- Keys: digits, + − * x / ^ % ! ( ) and the point (also a comma), Enter or = works it
  out (unless a control other than a key has the focus: then Enter presses it), Space
  presses the focused key, Backspace, Delete (C), Escape (AC), the arrows move between
  keys as a grid, Tab through every control; Ctrl+1, 2, 3 choose the mode, Ctrl+H the
  History pane, Page Up and Page Down move the History list, Ctrl+C copies the result (plain digits), Ctrl+V pastes a number (at
  most 64 bytes; anything that is not a number is ignored).
- History: every result, newest first, grouped Today, Yesterday, Earlier, kept in
  `$XDG_STATE_HOME/sash/calculator-history` (else ~/.local/state/sash; the folder 0700,
  the file 0600, written through a temporary file and a rename), at most 233 entries
  (PROPOSAL), the oldest dropped first; the exact result is kept, so a click on an
  entry puts its whole result into the sum. Clear empties it and deletes the file.
- Convert: Currency (only while online), Length, Area, Volume, Weight, Temperature,
  Speed, Time, Data (the unit lists are PROPOSAL); it opens on Currency (EUR to DKK)
  once rates are there, unless the user chose a kind; with no rates the unit pickers
  are disabled, exact factors (the inch 0.0254 m,
  the pound 0.45359237 kg, the US gallon 3.785411784 L), temperature by formula;
  worked out as typed, either row can be typed into, swap, ± and copy.
- The window grows with its mode (Basic 377, Scientific 610, the History pane 233
  more): sash-ui gained `Ctl::request_window_size`, which draws a floating window at a
  new size (sash-wm already takes a floating client's committed size); a tiled,
  snapped, maximized or fullscreen window keeps its size (PROPOSAL; the keypad flexes).
  A window too narrow for its mode and the pane together shows the pane alone (the
  History button takes it away again). Tested against sash-wm:
  `a_floating_window_takes_the_size_it_asks_for` and `a_tiled_window_keeps_its_tile`
  (sash-wm/src/tests/window_size.rs).
- Sums, results and history are the user's data: never logged or recorded.
- The glyphs (operators, equals, backspace, pi, √, history, swap, copy, the chevrons,
  the check) are the mockup's own shapes, drawn by the app as masks
  (src/app/glyphs.rs), not added to the Tabler set. DM Sans has no ʸ, ˣ, ⁻ or ∛:
  keys draw the raised part as a small label, and the sum reads asin, acos, atan,
  "^−1" and "³√".
- Tests: sash-calculator 42 (the evaluator with two property tests, numbers, units, the
  rates parser with hostile files and a property test, the cache and the worker,
  history in a temporary folder, glyphs, and the window: goldens of Basic dark and
  light at 1x and dark at 2x, Scientific dark and light (2nd), History dark and light,
  an error, Convert dark and light, the mode menu; every control named; the keyboard;
  Enter on a focused control; arrows; History; the online switch with a stand-in
  fetcher, never the network; Convert; the window's size; shrinking results; the
  scientific keys; Page keys; Currency first and no empty pickers; a 1280 x 1400 tile
  and a 377 x 518 window in every mode with and without the pane draw). sash-wm: `start_calculator_starts_nothing_when_missing`,
  `a_second_start_brings_the_window_forward`,
  `the_calculator_reads_the_settings_and_blurs_and_nothing_more`,
  `the_calculator_started_for_real_reads_settings_and_its_apps_get_nothing`, the role in
  every role list, `calculator.online` in the settings tests. sash-ui:
  `the_calculator_is_a_built_in_entry`, the icon in `every_app_icon_draws`. Settings:
  `calculator_online_switch_deletes_the_rates_when_turned_off` and the Privacy golden.
  sash-theme: `the_calculator_colour_is_the_design`.
- Known limits: no rates refresh while the window stays open past a day (fetched when it
  opens and when the setting is turned on); the result line shows a number being typed,
  not a live preview of the sum; in a tall tile the keypad keeps its height and the
  display takes the rest.

## Desktop items, as built (owner, 2026-12-15)

docs/desktop-investigation.md (D1 and D2 together); values in docs/design.md,
"DESKTOP" (PROPOSAL values marked there).

- Where: sash-shell draws the desktop folder (XDG_DESKTOP_DIR from user-dirs.dirs via
  sash-files' places code, else ~/Desktop; a desktop folder equal to the home folder
  shows nothing) on the wallpaper's own background-layer surface (namespace
  "wallpaper"), damage-limited: a hover, a selection change or a moved item redraws
  only its cells (each cell's look is compared before and after a change). The model
  is `sash_shell::desktop_items` (grid, keyed positions, app shortcuts, the folder's
  watch); the glue is `sash-shell/src/shell/desktop.rs`. sash-shell now depends on
  sash-files' library (approved) and on nix's `inotify` feature (approved).
- The setting `desktop.icons` (on, off; default on) is on the closed list, validated
  in sash-wm/src/settings.rs and shown in Settings > Appearance ("Show items on the
  desktop"). Off: no Desktop exists (nothing read, drawn or watched; the worker
  threads and the inotify watch end), the wallpaper's keyboard interactivity is none.
  The shell waits for the compositor's settings before reading the folder, so with
  the setting off the folder is never read.
- The keyboard: with items shown the wallpaper's layer surface asks for the keyboard
  on demand (a new sash-ui `Ctl::set_keyboard`); a click on it takes the keyboard
  (sash-wm's existing on-demand rule), a click on a window gives it back. mod+D (a new
  keybind row, `FocusDesktop`, not global, in docs/keybinds.md and Settings' list)
  makes sash-wm find the shell's mapped background "wallpaper" surface with an
  interactivity other than none and give it the keyboard as a click would
  (`focus_desktop` in layer_shell.rs). No protocol change: sash_shell_v1 stays at 11.
  While the desktop holds the keyboard, focus follows the pointer is paused (sash-wm's
  existing rule for a layer surface with the keyboard).
- Placement: fixed cells from the usable area's top-left (the dock's zone off its
  edge, then the outer gap), top to bottom then left to right. Each item keeps its
  cell; new items take the first free cell; a paste or a drop from elsewhere places
  the made items from the cell after the cursor or the drop cell.
- Positions are kept in ~/.local/state/sash/desktop (mode 0600, the folder 0700) as
  SipHash-2-4 hashes of the names under a random 128-bit per-user key (from
  /dev/urandom, in the same file), never names; at most 4181 kept, the file at most
  256 KiB; entries of items gone are dropped when the folder is read.
- Selection and keys as in docs/desktop-investigation.md: click, Ctrl+click,
  Shift+click (a range in grid order from the anchor), a box from empty desktop (Ctrl
  or Shift adds to the selection), a click on empty desktop clears, Ctrl+A, Escape;
  arrows move to the nearest item in that direction (Shift extends, Ctrl moves the
  cursor only), Home, End, Tab, Space; Enter or a double-click (Files' 400 ms) opens;
  Delete moves to the Trash, Ctrl+Z undoes (34 kept, as Files); F2 renames in place;
  Ctrl+C, Ctrl+X, Ctrl+V in Files' formats (x-special/gnome-copied-files and
  text/uri-list); Ctrl+Shift+N a new folder; the menu key or a right click opens the
  menus. File operations are sash-files' (its worker threads and run_job).
- Opening: files with their default app (mimeapps.list), with an xdg-activation token
  asked for with the wallpaper surface, as Files does; the Text Editor and Gallery
  through sash-wm. Folders: with the default app for inode/directory, because Files'
  StartFiles request carries no folder (open question below); when that default is
  Files itself (a built-in started by sash-wm), Files is started or brought forward
  at its own place, not at the folder. An app shortcut is a
  small .desktop file (`Type=Link`, `X-Sash-App=<desktop file id>`) written by "Add to
  desktop" in the dock's and the launcher's app menus; opening it resolves the id and
  starts the installed entry through the shell's normal path. A .desktop file on the
  desktop that names no installed app (or has any other content) is a plain file:
  never run, opened only as text in the Text Editor. "Desktop entry" is judged by the
  name in any case (`.DESKTOP` too) or the type application/x-desktop.
- Moving: a drag of the selection is a normal Wayland drag (start_drag at 8 px, the
  drag picture as Files'); over the wallpaper the flashlight shows (driven by the
  compositor's drag motion); dropped on the desktop the dragged items keep their
  arrangement relative to the held one, taken cells pass to the next free cell, and
  the items glide 233 ms into their cells (off with Animations off); dropped on a
  folder they move into it (Ctrl copies). Drops from other clients copy into the
  folder (Shift's move, as Files), at the drop cell or into a folder under the
  pointer. The Trash is never a source. A drop on the desktop itself is not read
  again at the drag's end, so its glide runs (a fake-time test). The double-click
  memory follows the item's name across readings (found by the release-build run of
  the end-to-end drag test: a press on another item within 400 ms of a drop opened
  it instead of dragging it).
- The folder's watch: an inotify watch (create, delete, moves, attributes, close
  after write) on a thread that wakes the shell; changes within 144 ms are read as
  one. A folder made later is watched once it exists.
- The menus are an overlay layer surface with the keyboard, closed by a press outside
  it (a background surface's popups would be drawn under the windows). The right
  click that opens one is a click on the wallpaper, so the wallpaper holds the
  keyboard on demand underneath; when the menu closes the keyboard returns to it, so
  Rename's field gets the typing and Copy and Cut reach the clipboard (tested end to
  end).
- Settings: the switch sits under the wallpaper row on the Appearance page, with no
  heading of its own (Settings' pages do not scroll and a "Desktop" heading did not
  fit at the golden's height).
- Icon theme, interface font and appearance changes draw the desktop again whole.
- Behaviour change in sash-wm (M15b's rule, made true over the wallpaper): a gap
  between tiles belongs to nothing. Before, a press in a gap fell through to the
  wallpaper's layer surface below the windows (harmless while the wallpaper took no
  input); now a plain press in a gap with no layer surface above it is swallowed: it
  focuses nothing and reaches no client, so it can neither take the keyboard from the
  window nor select an item hidden under the tiles. A drag and drop over a gap goes
  to the tile it borders (as M15b says), never to the desktop under it.

Tests: sash-shell desktop_items (grid placement, the first free cell, points to
cells, flashlight values, group landing; SipHash test vectors, the positions file
never holding a name, per-user keys, broken files; shortcut resolution and "add never
overwrites"; the watch waking and stopping; the model: placement kept across
readings, names never in the positions file or any Debug output, click/Ctrl/Shift/box/
Ctrl+A/Escape, a press on several keeping them for a drag, arrows and Enter, double
click opening a shortcut as its app and a fake one only as text, dragged groups and
taken cells, a drop on a folder and its undo, drops from elsewhere (copy and move),
Trash with undo and rename keeping the cell, the clipboard formats, the menus' rows,
per-cell damage), sash-shell look (desktop-dark-x1, desktop-light-x1,
desktop-drag-dark-x2; the dock menu with "Add to desktop"), sash-wm
tests::desktop_items (mod+D gives the desktop the keyboard and moves its selection,
nothing with desktop.icons off, and a file made in the folder appears through the
watch; a drop from another client is copied into the folder; with the items off the
folder is never read; the desktop's own drag through the compositor moves an item to
an empty cell and moves another into a folder item; Rename and Copy from the
desktop's menu (the keyboard returns to the desktop, the clipboard is set, the typed
name is used); a click in a gap between two tiles reaches neither the desktop nor the
keyboard focus), sash-shell desktop_items' glide test (fake time: running halfway,
done after 233 ms, none with Animations off, the cell final at once), the settings
key's validation. The look goldens use a made-up icon theme and MIME database (as
Files' tests), never the host's.

Known limits:
- Settings cannot be opened at a page: "Wallpaper…" opens Settings where it was.
- Files cannot be pointed at a folder through sash-wm: folders open with the
  default app for folders (Files as an ordinary client when it is the default), and
  "Show in Files" opens Files at its own place. (Superseded, owner 2026-12-16:
  sash_files_v1, "Files: opened at a folder, and a path to type".)
- With tiled windows the wallpaper is covered (the tiles' cells include their gaps),
  so drops reach the desktop only where no tile is.
- Ctrl and Shift during a drag from another client are seen only while the shell has
  the keyboard; otherwise a drop copies.
- Non-UTF-8 paths cannot be opened (the Exec field codes); they can still be moved,
  copied, renamed and trashed.
- An item dragged away stays drawn in its cell until the drop.
- Items beyond the grid's capacity (more items than cells on the output) are not
  shown; they are still in the folder and come back when cells free up.

Open questions (for the owner): a StartFiles request carrying a folder (sash_shell_v1
12); opening Settings at a page; whether the desktop should keep sloppy focus paused
while it holds the keyboard.

## Power, as built (owner, 2026-12-16)

docs/display-manager-investigation.md, part 2, with the owner's answers 6 and 7; rules
in CLAUDE.md, "Power (owner, 2026-12-16)".

- **Settings** (sash-wm's settings.rs, pickers in Settings > Power): `power.screen_off`
  (never, 1, 2, 5, 10, 15, 30 min; default 10), `power.lock` (the same; default 5),
  `power.sleep` (never, 15, 30, 60, 120 min; default never). Values are "never" or the
  minutes; anything else is refused.
- **The idle clock** (sash-wm's idle.rs): every input resets it: keys (presses and
  releases), motion, buttons, scrolling, and touch, gestures and tablets (otherwise
  unhandled). One calloop timer, armed for the earliest time still to come; input only
  moves the clock's start (no timer churn per motion), and a timer that fires early
  re-arms. Each time fires once per idle period. When several are due at once they go
  in the order screen off, lock, sleep. While the session is locked, screen off and
  sleep still run; the lock is not sent (it counts as done). While the session is
  switched to another VT (DRM pause) the clock is held, since the user's input goes
  elsewhere; coming back counts as input. The debug synthetic socket feeds the same
  handlers, so in debug builds it counts as input too.
- **Screen off**: DRM turns the CRTC, its planes and connector off (Smithay's
  `DrmSurface::clear`, the call the reconnect path already used) and stops rendering
  through a third pacer flag (`blanked`, next to the session and the connector): no
  frames, no frame callbacks, the flip watchdog reset and quiet, renderer retries
  skipped, gamma deferred. A frame waiting for its flip turns the CRTC off when the
  flip completes (an atomic modeset during a pending flip would be refused). The output
  counts as dark for the session lock, so a lock (or the shell's lock before sleep) is
  confirmed at once. If the driver refuses to turn the CRTC off, nothing is blanked
  and the output is not marked dark (a stale frame of the session is never left up
  looking locked); the same for a refusal after a pending flip, which also redraws.
  On: the reconnect recipe (CRTC cleared, state reset, buffers reset, a full modeset,
  gamma read and set again, a full redraw). A reconnect while blanked does not light
  it; coming back from another VT counts as input and turns it on. Nested: nothing is
  turned off, only the state is kept, the next input is delivered as usual, and no
  `sleep` is sent (the computer is the host's; sash-wm only sees the input that
  reaches its window).
- **The waking input reaches nothing**: the key press (and its release), the button
  press (and its release), the motion (the pointer does not move) or the scroll that
  turns the screen on reaches no client and runs no keybind. Exception: Ctrl+Alt+Fn
  still switches VT (the keyboard is never trapped). A release whose press was
  delivered before the screen went off is still delivered.
- **Lock**: the existing `lock` event, the same path as mod+L.
- **Sleep**: a new sash_shell_v1 event `sleep` (version 12; the shell binds up to 12).
  The shell locks (`suspend_after`, as the launcher's Sleep) and runs
  `systemctl suspend` once locked; already locked, at once; no lock possible, at once.
  The shell's power actions go through a runner given only by main.rs
  (`with_power(power::run)`); every other Shell (all tests) has one that runs
  nothing, so no test can suspend, restart or power off the machine.
  Where systemd does not run the computer (no /run/systemd/system), power actions go
  through elogind's `loginctl` and Keep awake through `elogind-inhibit` (power.rs).
- **idle-inhibit**: zwp_idle_inhibit_manager_v1 (Smithay 0.7's `idle_inhibit`, binds
  counted), open to every client. An inhibitor holds all three times while its surface
  (its root surface) is a mapped, not minimized window and the session is not locked.
  Re-checked on inhibit and uninhibit, after every arrange, and when the session locks
  or unlocks; dead surfaces are dropped. When the hold ends the clock starts again from
  that moment (a film that ends does not blank the screen at once).
  ext-idle-notify-v1 is not offered (docs/trust.md).

Tests: sash-wm idle.rs (each time once at its minute, never, locked, inhibited),
settings.rs (`power_times_are_pickers`, bad values refused), pacing.rs
(`blanked_stops_and_unblanked_redraws`), tests::power (the defaults' order; every kind
of input holds the clock off; no frame while off; sleep at its minute and once;
redrawn when on; never fires nothing; the waking key, media key, click, motion and
scroll reach nothing and the next ones do; an inhibitor holds everything, its end and
a minimized window restart the clock, a bare surface's holds nothing, every client sees
the manager and nobody sees idle-notify; the real shell with the screen off gets
`sleep`, locks at once and asks its runner for `suspend`). sash-settings: the Power
page goldens (dark and light at x1) and its pickers; the other Settings goldens
changed only in the sidebar (checked pixel by pixel: every difference is at x < 233),
except the wallpaper gallery, whose thumbnails' circles also differ (6315 pixels, at
most 16 levels): that is older drift hidden by the golden's tolerance; the base commit
renders them exactly as the new golden does (0 pixels differ at x >= 233), and with
the sidebar's change on top the old golden went past the tolerance.
Also tests::power: the clock waits while the session is away and counts from the
return; nested, the input is delivered and no `sleep` is sent.

Known limits and open points:
- Quick settings' Keep awake (owner's rule, 2026-12-12, "Panels from the mockups"):
  besides its logind inhibitor, the shell sends sash_shell_v1 `set_keep_awake` (version
  12) whenever Keep awake turns on or off or its inhibitor ends; sash-wm holds the idle
  clock while it is on, as a shown window's inhibitor does, and lets go when the shell
  goes away (tests::power::keep_awake_holds_the_clock_until_off_or_the_shell_goes).
- Turning a real screen off and on is seen only on hardware (docs/m9-stage-c.md, run
  6).
- The desktop items' open question about a StartFiles request with a folder
  mentioned sash_shell_v1 version 12; `sleep` took 12, so that would be 13.

## The login screen, as built (owner, 2026-12-16)

Superseded in part (owner, 2026-12-23): greetd is replaced by Sash's own sash-dm, and
sash-shell/src/greetd.rs by sash-shell/src/dm.rs (the last section of this file).

docs/display-manager-investigation.md, part 1, option A; details in
docs/login-screen.md, trust in docs/trust.md, design in docs/design.md ("LOGIN
SCREEN").

- sash-wm `--greeter` (sash-wm/src/greeter.rs): only /usr/bin/sash-greeter starts
  (programs.rs; role `Greeter`: layer-shell only, plus `GREETD_SOCK` in its clean
  environment); no shell, apps, terminal or autostart; no settings read or written;
  every keybind and mouse binding off but the VT switch (quit in debug builds); no
  keys recorded; no synthetic input socket. sash-greeter's exit code comes back
  through the privileged reaper (`Trust::exited`, greeter mode only): 0 stops
  sash-wm, anything else restarts it with the shell's backoff; 5 starts in 60 s and
  sash-wm exits with an error.
- sash-greeter, a second binary of sash-shell (src/greeter_main.rs, src/greeter/,
  src/greetd.rs): the lock screen (crate::lockscreen) with its login parts
  (src/lockscreen/login.rs: the user and session pickers, the prompt in the field,
  the user's picture in the avatar); the built-in wallpaper (the dark stand-in);
  greetd's protocol on a worker thread; replies paired with their requests in order,
  so a reply to something a later cancel ended is dropped. sash-ui gains
  `Ui::set_field_masked` (a visible PAM question).
- New dependency of sash-shell: serde_json (approved for Software; its Value type
  only, no derive). Not in sash-wm's normal or build tree.
- greetd runs `start_session`'s `cmd` as `/bin/sh -c "exec <cmd joined by spaces>"`
  (its session/worker.rs, read 2026-12-16), so `greetd::shell_words` single-quotes each
  argument; a test runs the result through the real /bin/sh.
- Files for installation (never installed by Claude): data/sash.desktop and
  tools/greetd/config.toml.

Tests: sash-wm tests::greeter (the role's globals; keybinds and mouse bindings off;
no settings path and no shell; exits: 0 stops, others restart, the cap stops with an
error), args_tests::greeter_flag; sash-shell greetd's encoding, decoding and framing
(the length cap), greeter::data (passwd, session folders, memory, the shipped session
file, pictures only from AccountsService's folder), greeter::tests against a fake
greetd (the right password starts the chosen session and remembers it; a wrong one
shows the message, cancels and asks again; info and error messages answered with null,
a visible question unmasks the field; another user cancels and starts over; no greetd
says so and the power buttons work; every control named; nothing typed or named is
printed, run in a child process), goldens login-dark-x1, login-dark-x2 and
login-users-dark-x1; the lock screen's renders are byte-identical before and after.

Known limits: one output (the greeter's surface goes where sash-wm puts it); no
keyboard layout picker (XKB_DEFAULT_* from greetd's environment); no accessibility
adapter (as the lock screen); pictures only from AccountsService; at most 8 users and
8 sessions; the greetd details listed as unverified in docs/login-screen.md.

## Files: opened at a folder, and a path to type (owner, 2026-12-16), as built

- A new privileged protocol, sash_files_v1 (protocols/sash-files-v1.xml, version 1),
  modelled on sash_gallery_v1 and sash_text_editor_v1 (no sash_shell_v1 bump: the Text
  Editor and Gallery each have their own small protocol, so Files does too): `open(path)`
  from the shell only, an `open(path)` event to Files only. Seen by the shell and Files;
  every other role and every ordinary client neither sees nor can bind it. sash-wm
  (sash-wm/src/files.rs) checks only that the path is absolute and at most 4096 bytes,
  keeps at most 16 while it starts Files from the fixed list (`start_files`, which now
  also drops what waited when Files is missing, cannot start or goes away), passes them
  on when Files binds, then straight to it and brings its window forward. Paths are
  never opened, logged or recorded. sash-ui: `Ctl::has_files`, `Ctl::open_in_files`,
  `Event::Files(FolderToOpen)` (no Debug output of the path).
- The shell: a desktop folder (Open) whose default app is Files, a recent folder in the
  launcher whose default is Files, and the desktop menu's Show in Files (the desktop
  folder) go through it; another default file manager still gets the path through its
  Exec line. The built-in entry's Exec is `sash-files %f`, and sash-files takes a first
  argument (a folder; a file opens its folder with it selected) when started outside
  Sash, as an ordinary client.
- Files navigates the shown tab (a step in the history, as opening a folder item does);
  a file opens its folder with the file selected (the existing reselect-after-listing);
  a path that is gone opens its folder when that is there.
- The path bar (sash-files/src/app/path_bar.rs; docs/design.md "FILES"): the crumbs' row
  is pressable ("Path"); a press on its empty part, Enter on it or Ctrl+L turns it into
  the compact text field with the path all selected ("~" for home); Enter goes there
  (`~`, `~/x`, absolute; a file: its folder with it selected); a bad path shows one of
  three fixed messages in the message row (no path in them) and keeps the field;
  Escape, a click elsewhere or the keyboard leaving brings the crumbs back. While the
  field has the keyboard, Delete, Backspace, Ctrl+A/C/X/V/Z, F2 and the Menu key edit
  the text and never act on files.
- sash-ui's text field gains `Node::limit` (the path field holds 4096 characters, not
  256) and a whole-text selection (`Ui::select_all_field`, `Ui::field_all_selected`):
  typing replaces it, Backspace empties the field, an arrow, Home or End ends it; drawn
  in the Text Editor's selection colour. No other selection.

Tests: sash-wm tests::files_open (who sees it; paths wait, are refused when relative or
empty, ignored from Files, relayed when Files binds and at once while it runs; at most
16 wait; nothing waits when Files is missing; the real Files navigates to a folder and
to a file's folder with it selected), tests::desktop_items::
a_desktop_folder_opens_in_files_at_that_folder (the real shell), tests::record::
files_paths_never_reach_a_bundle (a marker path in no bundle file or log line), the
greeter does not see it; sash-files tests/window.rs (a click, Enter and Ctrl+L open the
field, Escape, Tab and a click elsewhere close it, Delete and Backspace edit; Enter on a
folder, `~`, `~/x` and a file; bad paths; sash-wm's open navigates and the argument
opens there; goldens files-path-dark-x1 and files-path-light-x1, looked at); sash-ui
tests/widgets.rs a_field_with_all_its_text_selected; path_bar::tests (expansion).

Known limits: the field has no caret movement or partial selection (the whole text, or
the caret at the end); a path that is not UTF-8 shows lossily in the field (Enter on it
unchanged keeps the folder); no completion; relative paths are refused.

## More than one window of Sash's own apps (owner, 2026-12-16), as built

- Files, the Text Editor, Gallery, Software, the System monitor and the Calculator may
  run as several processes (one per new window asked for); Settings stays one window.
  Each copy is its own process with its own privileged connection of the app's role,
  started from the same fixed list.
- sash_shell_v1 version 13 (protocols/sash-shell-v1.xml): `start_new(app)` with an
  `app` enum (settings, files, software, text_editor, gallery, system_monitor,
  calculator; an unknown value starts nothing) starts another copy whether or not one
  runs; for settings it is start_settings (started when not running, else brought
  forward). The start_* requests keep their meaning: start only when none runs (the
  System monitor and the Calculator bring their window forward). One new request with
  an enum, rather than a start_new_* per app, because the apps are a closed list and
  the shell already names them; the start_* requests stay for older shells.
- sash-wm (sash-wm/src/trust.rs): one `start_app(app, again)` behind every start (the
  per-app functions are now one-line wrappers), `Trust::instances(role)`, and
  `MAX_INSTANCES` = 16 copies per app (a start beyond it is refused and logged, so a
  stuck key or button cannot start copies without end). No restart or backoff applies
  to these apps (only the shell is restarted). A closing copy drops what waits for the
  app (the queued paths of Files, the Text Editor and Gallery) only when no other copy
  of it runs (another copy still starting will take them).
- The relays (sash_files_v1, sash_text_editor_v1, sash_gallery_v1): a path goes to the
  copy whose window was focused most recently (the focus history, minimized windows
  included), else to the copy that bound last; that copy's window is brought forward.
  With none running the path waits and one copy is started, as before. The Text
  Editor's `start` while it runs still sends `new_document` to a running copy (the
  launcher's Open and Files' New document are unchanged).
- `press_modifiers(modifiers)` (version 13): the shell's surfaces never take the
  keyboard (the dock is Keyboard::None), so wl_keyboard never tells it about Shift.
  sash-wm sends the modifiers held (Shift, Ctrl, Alt) right before a pointer press
  reaches one of the shell's own surfaces, never for a press elsewhere.
- sash-ui: `Pointer::Middle` (BTN_MIDDLE's press; widgets ignore it), `Ctl::start_new`
  with `OwnApp`, `ShellEvent::PressModifiers`; the shell binds version 13.
- The shell (sash-shell/src/shell.rs): a middle-click on a dock tile, or a click with
  Shift held at the press, asks for a new window of its app: Sash's own apps but
  Settings get `start_new` while they have a window; any other app is launched again
  (its entry, with a new activation token; its `new-window` Desktop Action is not used,
  plain Exec is what the menu's New window already did); an app with no window starts
  as usual; Settings is brought forward. A plain click is unchanged. The dock menu's
  New window (Action::NewWindow) now shows for every running app but Settings, on the
  app tile and on a window's own tile. The launcher is unchanged.
- Open point for the owner: the dock is Keyboard::None and never takes the keyboard,
  so its menu cannot be opened with the menu key; a middle-click or Shift+click has no
  keyboard way for Sash's own apps (for other apps the launcher's Open starts them
  again). The same gap already exists for the dock menu's Pin, Move and Close all.
  Proposal (not built): a New window row in the launcher's app menu while the app has
  a window (but for Settings).
- The apps: Files' state file (remember.rs) and Gallery's favourites (store.rs) were
  written through a fixed temporary name (`.files.tmp`, `.gallery.tmp`) that two
  copies saving at once would share; now `.<file>.<pid>`, so the last rename wins and
  nothing interleaves. Gallery re-reads its favourites before each change, so two
  copies do not undo each other's favourites. Left as last writer wins: the
  Calculator's history (each copy rewrites the list it holds; a per-process temporary
  file already), Files' view memory. No lock files or unique names anywhere. The Text
  Editor keeps no state file; its saves use unique temporary names and check the
  file's stamp, so a change by another copy is noticed. Software: one window per
  process; each copy has its own install worker (one job at a time per copy); the
  flatpak CLI locks the user installation itself, so two copies' jobs queue or one
  fails with flatpak's message; its online cache uses per-process temporary names; a
  copy's installed list refreshes after its own jobs only (known limit). The System
  monitor writes nothing; sash-wm sends every not-responding event to every binding.

Tests: sash-wm tests::new_instances (start_new starts a second copy, start_files does
not, the cap of 16 holds, every app but Settings counts on its own; Settings never gets
a second copy; a folder goes to the copy focused last and its window comes forward,
waits and starts one copy with none running; what waits is dropped only with the last
copy; press_modifiers for a Shift press on the shell's surface only),
tests::shell_app::a_middle_or_shift_click_on_a_tile_opens_a_new_window (the real shell:
a middle-click and a Shift+click on Files start copies, on Settings it is brought
forward, on another app a token is asked for (launched again), a plain click still
brings the window forward); sash-shell menu::tests::
new_window_for_sashs_own_apps_but_not_settings (the dock's menus). Starts in
tests are recorded, never spawned (`Trust::fake_starts`, test builds only).

## The dock's settings and the launcher key (owner, 2026-12-16), as built

From the Settings mockup "Desktop and dock" (the rows Icon size, Hide the dock until the
pointer reaches the edge, Show the tray, Open the launcher with). sash-wm keeps and
checks the keys (settings.rs); the shell applies the three dock keys from the settings it
already reads (no new sash_shell_v1 request or event); sash-wm applies `launcher.key`.
Settings' rows come later (sash-settings is untouched).

- **Keys** (closed list; Settings only may set them):
  - `dock.icon_size`: 34, 44, 55, 72 or 89 (px); default 55, today's dock. PROPOSAL
    (docs/design.md, "Dock"): 34, 55 and 89 from the Fibonacci scale, 44 (the launcher
    glyph's size in the dock) and 72 (the clock's width) between them; 34 is the
    smallest that keeps the right zone (34 high buttons, the 72 wide clock) inside the
    dock. The icon sets the tile (icon x icon), the dock's thickness (icon + 2 x 21) and
    its zone (thickness + 13): 76/89, 86/99, 97/110, 114/127, 131/144. The padding, gap,
    margin, radius 34, separator, right zone and badge do not change.
  - `dock.autohide`: on or off; default off.
  - `dock.tray`: on or off; default on.
  - `launcher.key`: `super_space` (mod+Space, the default: today's keybind),
    `super` (mod pressed and let go alone), `alt_f1` (Alt+F1). mod is Super on a real
    session and Alt nested, as for every keybind.
- **Icon size**: the shell makes the dock again at the new size (the app tiles keep
  their order, the tray its items) on the same surface: a new size and exclusive zone in
  one request; the menus and popovers placed over the old tiles close. The minimize
  animation's tile rectangles are reported again from the new layout. Placed beside the
  dock from its live zone: the launcher and the popovers (through the usable area), the
  volume and brightness indicator (8 above the zone), the window switcher's width, and
  the desktop grid (items leave the zone free).
- **Hiding** (`dock.autohide` on):
  - The dock reserves nothing the whole time (windows use the space; it comes in over
    them). Reserving again while it shows would retile every window each time the
    pointer touched the edge. Panels placed beside the dock (the launcher, the popovers)
    add its zone to their margins themselves, so they still sit beside it.
  - Hidden, the dock's surface stays mapped, pushed off its edge by a negative margin
    (its far side at the screen edge; wlr-layer-shell allows negative margins and
    sash-wm's arranger places it there). Its place is final at once: hit-testing, the
    pointer and the usable area never wait.
  - The edge: a second shell layer surface, `dock-edge`, 1 px deep along the whole edge
    (anchored to the edge and both perpendicular edges), on the top layer, drawn clear,
    exclusive zone -1, never taking the keyboard. The pointer on it shows the dock.
    Chosen over leaving a sliver of the dock on screen (glass would show) and over a
    new compositor request (the shell can do it with what layer-shell has; no
    sash_shell_v1 version 14). The strip covers only the outer gap's last pixel row,
    which no window reaches; a fullscreen window is above the top layer, so the dock
    does not come over a fullscreen window (the strip is under it).
  - It shows at once when the pointer is on the strip or on the dock, or while it is
    held: a dock menu (a tile's, the tray's or the chevron's), a popover, the launcher
    (opened by its key it shows the dock), or a tile being dragged. Otherwise it hides
    377 ms after the pointer left (PROPOSAL).
  - Sliding: sash-wm draws the shell's dock (the shell's own top-layer surface named
    "dock"; another client's surface of that name never counts) gliding across its
    edge whenever its place moves across it: 233 ms, the design's curve, interruptible
    from where it is drawn (ghosts.rs, `DockMotion`); along the edge it is always at
    its place. A new dock surface (another edge) or output size starts at its place,
    so the dock never glides across the screen; the axis comes from the surface's
    anchor. Animations off: it is there at once. Only the drawing moves.
  - Focus: the strip and the dock are layer surfaces, so the pointer over them keeps the
    focus (focus.rs); moving off the dock onto a window is a real motion and focuses it
    as anywhere else. Placement at the pointer treats them as before (over a layer
    surface: the focused tile).
  - The minimize animation's tile is the tile's place: off the edge while the dock is
    hidden, so a minimized window travels into the edge where the dock waits.
- **The tray off** (`dock.tray` off): no capsule and no chevron, the dock shorter; a
  tray or chevron menu that is open closes. The watcher keeps the items (both watcher
  names stay owned), so on again they show at once.
- **The launcher key**: the keybind table is unchanged (its mod+Space row, so Settings'
  generated shortcut list does not change); seat.rs drops that row's action unless it is
  the choice, and Alt+F1 (Alt with neither Ctrl, Shift nor Super; no row uses F1, and
  Ctrl+Alt+F1 stays the VT switch) opens the launcher when it is. The tap: the mod key
  pressed with nothing else held arms it; any other key press, a button or a scroll
  disarms it; its release toggles the launcher after the release went to the client (the
  client saw the press too, so no key is left held). Not while the session is locked,
  in the greeter, with the window switcher open, or for the press that wakes the screen.
  docs/keybinds.md lists the three choices (generated, "Opening the launcher").
- **Tests**: settings validation (every value, refusals, only Settings may set them);
  the dock's tiles, thickness and zone at every size, the order kept, the tray hidden
  and back (sash-shell unit tests); goldens of the dock at 34 and 89; the glide (fake
  time: across only, interruptible, the first drawing, a new surface or output size at
  its place); in the harness, the zone at 89, 34 and 55 with the window's minimize
  tile icon x icon inside the dock, autohide reserving nothing, hiding, the strip on
  the last pixel row bringing it back, the launcher holding it and sitting beside it,
  off again, and a left dock hiding off the left edge; the tray off and on
  with a new item kept meanwhile; the launcher key's three choices, a tap with a key or
  a click between being no tap; the choices clash with no row under either modifier.

## The lock screen to mockups 46 and 47, as built (owner, 2026-12-16)

The lock screen's side of mockups 46 (its picture, blur, clock and notifications) and
47 (widgets in three places). Everything is in the lock preset (`lock.preset`,
`lock.preset.1` to `lock.preset.8`): no new setting key. Settings' page for it is a
later step (it builds on the library below); Settings' current editor keeps working
unchanged. Values in docs/design.md ("LOCK SCREEN"), the new ones marked PROPOSAL.

- The preset value (sash-shell/src/lock_presets.rs; sash-wm/src/settings.rs checks
  the same and never opens a path). Fields in this order, each at most once, defaults
  never written, so an old value reads and writes byte for byte as before:
  `widgets` (the old row, kept for old presets and the current editor) or `places`
  (`kind:place:col:row:cols:rows[:zones]`, `place` left, centre or right), `desktop`,
  `picture` (`colour:<dark|graphite|teal|blue|plum|ember>` or `folder`; none: the
  preset's own picture when `wallpaper` is given, else the desktop's, as before),
  `blur` (0, 13, 21, 34, 55), `clock` (top, middle, bottom-left), `date` (on, off),
  `notifications` (count, hidden), then `wallpaper` (the picture, or with
  `picture=folder` the folder: an absolute path, taking the rest of the line).
- Old presets: the row is moved into the places when shown (`migrate`: a 2-cell widget
  on the middle cells goes to the centre, the others to the side their middle lies on,
  lower row nearest the centre first). Nothing is rewritten until the preset is edited
  with the places' methods.
- The library for Settings' editor (`Preset`): `layout()` (the widgets in the places,
  the old row moved), `add_at(kind, place, col, row, span) -> Result<index>`,
  `move_to(i, place, col, row)`, `resize_to(i, col, row, span)` (whole cells),
  `remove_at(i)`, `reset()` ("Start over": music in the centre), `can_place`,
  `is_free`, `free_cells`, `sizes_at`, `validate(&[Placed]) -> Result<(),
  LayoutError>` (inside its place, a size the place allows, no overlap; `add_at` also
  refuses a second widget of a kind, as before); `picture()` (the source as shown), `picture_path()`, `look()`;
  `lock_presets::geometry` (the band's cells, places and widgets in mockup px,
  `cell_at` and `snap` for a drag); `Place::sizes`, `Kind::sizes`, `Span::label`
  ("rows x cols", the mockup's labels), `Swatch`, `BLUR_STOPS`. A preview with the
  editor's plates: `lockscreen::preview_with(.., Editor::Places, ..)`; the old
  `preview(.., grid, ..)` is unchanged.
- The lock screen (sash-shell/src/lockscreen.rs): the band of three places (the centre
  under the notification cards, the sides beside, their lower rows level; an empty
  side keeps its width so the centre stays centred); the clock at the top, in the
  middle or in the bottom left (a layer over the lower part; with it the avatar
  moves above the field's line, as every mockup draws it); the date on or off;
  notifications hidden or counted. On a screen narrower than the band, a preset in the
  old row's form shows as the old row did (so an old preset loses nothing there); a
  preset in places shows its centre only. The bottom-left clock lets the left place
  show only clear of its real rectangle (55 beside or 13 above; measured after layout,
  laid out again once when that changes). Only the music widget takes input in any place
  (`on_widget` is the card's rectangle, as before). Nothing above the field moves
  between the views in any clock place (tested). sash-ui gains `Ui::set_width`.
- The picture (sash-shell/src/shell.rs, `LockPicture`): made on the existing glass
  worker thread with the glass (the job's key includes the source, the blur and the
  folder's turn): the desktop's pixels, its own picture or the folder's next one
  decoded by the wallpaper loader (its caps), a plain colour filled, then blurred
  (`lockscreen::blur_picture`: at 1/4, 1/2 or full size by the sigma, a three-pass box
  blur, scaled back up bilinearly; 55 px at 5120 x 1440 is the same cost as the glass's
  blur). A folder lists only its own picture files (hidden ones and subfolders left
  out), in name order, at most 1000; the turn is in memory only and moves on after
  each unlock, when the next picture is made. Names and paths are never logged.
- The login screen gets the same picture: the shell shares what the lock screen draws
  (`login_background::share_pixels`: the blurred picture or the colour as a PNG at the
  lock screen's size, written in the user's own folder and renamed into place;
  `sash_ui::wallpaper::encode_png`). An unblurred file is still copied as it is.
  Chosen over the greeter blurring it: the greeter has no settings to know the blur
  or the colour from, a colour has no file, and a copy of the sharp picture would
  show other local users more than the login screen does. Cost: the PNG of a
  blurred 5120 x 1440 picture is a few MB, written once per change of picture.

Left out (said so in docs/design.md): "Show in full" notifications (the lock screen
never shows notification text); the Weather, Batteries, Timer, Notes and Photo
widgets and "Hide details until you unlock"; the login screen does not follow the
clock's place.

Tests: lock_presets::tests (old values round-trip byte for byte, new values
round-trip, invalid ones refused, the 2048-byte cap, the old row moved, the old row's
edits as before, add, move, resize and remove, the geometry); sash-wm
settings::tests::lock_presets_are_checked and lock_presets_read_the_same_in_the_shell
(the places, the picture, the clock; whatever the library writes is accepted);
lockscreen::tests widgets_take_their_cells, only_music_takes_clicks_in_every_place,
a_narrow_screen_keeps_the_centre (and the old row there),
the_left_place_stays_clear_of_the_corner_clock, the_clock_in_its_three_places (the motion rule in
every clock place, with and without the date), notifications_hidden_show_nothing,
the_places_on_short_screens, the_lock_screen_looks (goldens lock-top-date,
lock-top-nodate-blur34, lock-middle-date, lock-middle-nodate-blur34,
lock-bottom-left-date-blur21, lock-bottom-left-nodate-teal: widgets in all three
places, 1920 x 1080 at scale 0.5); look.rs
login_screen::the_login_screen_shows_the_blurred_picture (the greeter draws the
shared blurred pixels exactly; a colour is shared the same way); shell.rs
lock_picture_tests (a folder's pictures in turn: hidden files, subfolders and other
files left out, any case, over again, empty; the picture made from each source, a
file kept for the login screen only unblurred; the folder moves on after an unlock); sash-theme
the_lock_colours_are_the_design_and_readable; sash-wm tests::shell_app (an old row
preset reaches the lock screen moved into the places).
## Standard protocols for apps (owner, 2026-12-16), as built

Eight globals, all unprivileged (every client sees them) and each leaking nothing
about other clients; Smithay 0.7.0's helpers behind sash-wm's own glue, every bind
counted (limits.rs). Modules: sash-wm/src/pointer_lock.rs, xdg_hints.rs,
surface_hints.rs. Tests: sash-wm/src/tests/protocols.rs (client side in
tests/client/hints.rs).

- **zwp_pointer_constraints_v1** (version 1) and **zwp_relative_pointer_manager_v1**
  (version 1): pointer lock and confinement, and relative motion (games, 3D apps, VMs).
  - A constraint is active only while its surface has wl_pointer focus, the same
    window (root surface) has keyboard focus, the pointer is in its region (when it
    starts), and nothing else owns the pointer: no move or resize grab, no drag and
    drop, no grabbed popup chain, the window switcher closed, no layer surface holding
    the keyboard, no session lock. One function (`refresh_pointer_constraint`) decides
    it again after every pointer motion, button and key, a keyboard focus change, the
    pointer refresh after a layout change, a new constraint and a destroyed one. From
    the keyboard-focus and pointer-refresh paths it runs in an idle callback: keyboard
    focus is given out from inside a pointer grab's end, where Smithay holds the
    pointer's lock (calling it there deadlocked, found by the mod+drag test).
    Smithay ends a constraint itself when its surface loses the pointer (mod+drag's
    grab clears pointer focus, so the grab breaks a lock at once). A persistent
    constraint comes back when the conditions hold again; a oneshot one does not.
  - Locked: each motion goes out only as relative motion; no wl_pointer.motion, no
    frame is requested (also with a cursor sash-wm draws), and the pointer never
    crosses into another window, so focus follows the cursor never moves it.
  - Confined: a motion that would leave the surface (or its region) slides on the axis
    that still fits, else the pointer stays. "On the surface" is the normal hit test, so
    a window above it, the outline and cut-off corners stop the pointer too.
  - The cursor-position hint: when a lock ends (destroyed, focus lost; not when a grab
    took the pointer) the pointer moves to the last hint the client committed while
    for that lock (also before it became active), if that point lies on the surface,
    with a wl_pointer.motion there; not a real motion (focus does not follow it). A
    client that dies or closes its window while locked leaves the pointer free
    (tested). Destroying the lock object is caught by
    sash-wm's own dispatch of zwp_locked_pointer_v1 (Smithay forgets the hint then).
  - Relative motion is sent for every real motion, also while locked and while pinned
    at an output edge (no frame then), to the surface with wl_pointer focus only;
    nobody gets it during a grab. On DRM it carries libinput's accelerated and
    unaccelerated deltas and its microsecond time. Known limit, nested (winit) and the
    synthetic socket: only absolute positions exist, so relative motion is the change
    between two positions (both deltas the same), and the host's cursor is not held
    by a lock.
- **xdg_wm_dialog_v1** (version 1): the modal hint is read from Smithay's toplevel
  state each time (never cached). A modal dialog that has a parent and is mapped and
  not minimized keeps keyboard focus from the parent: before keyboard focus is given
  out (`sync_keyboard_focus`, where every focus path ends) focus that has just moved to
  a parent with such a dialog (followed up to 8 deep) goes to the newest one, which is
  raised. Tested: a click on the parent, the pointer entering it, a key (focus_window);
  the switcher and the dock go through the same function, not tested on their own.
  Clicks on the parent are still delivered (only focus is held). Decision: only a focus
  *change* to the parent is redirected, so the typing guard (M19a) wins: a modal dialog
  mapped while the user types in its parent maps unfocused and the parent keeps the
  keyboard until focus leaves it and comes back (tested); likewise set_modal on a
  mapped dialog while the parent has focus. The dialog floats and centres over its
  parent by the forced-floating rule, as before.
- **zxdg_exporter_v2 / zxdg_importer_v2** (xdg-foreign, version 1 each): an imported
  parent is a parent like set_parent's. sash-wm now handles
  `XdgShellHandler::parent_changed`: forced floating and the parent to centre over are
  applied at once, not at the child's next commit. Behaviour change: this holds for
  plain xdg_toplevel.set_parent from every client too (before, at the next commit).
  Destroying the export or the import makes the child an ordinary window again. An
  unknown handle gives an import that is destroyed at once (Smithay). Known limit
  (Smithay 0.7): when the export is destroyed the import is not sent
  `zxdg_imported_v2.destroyed`; the relationship still ends.
- **wp_single_pixel_buffer_manager_v1** (version 1): Smithay draws such a buffer as a
  solid colour (nothing is imported). Known limits: until Scale S1 sash-wm offered no
  wp_viewporter, so a single-pixel buffer was a 1 x 1 surface (since S1, 2026-12-17, the
  viewporter stretches it); a window whose own buffer is single-pixel is
  probably drawn without the rounded mask (a solid colour does not go through the
  texture shader; read from the code, not verified on a GPU).
- **wp_content_type_v1** (version 1): accepted and kept in Smithay's double-buffered
  surface state; no behaviour changes. It could later drive: variable refresh rate or
  direct scan-out for `game` and `video` fullscreen windows, keeping the idle
  timers/screen-off away from a playing `video`, and skipping the inactive dim or night
  light's tint on `photo`.
- **wp_fractional_scale_manager_v1** (version 1): each fractional-scale object gets
  the output's scale at once (`Output::current_scale`). Until Scale S1 that was 1 on
  every output (preferred_scale 120); since S1 (2026-12-17) it is the output's scale
  (1 to 2, chosen in debug builds by SASH_DEBUG_SCALE until the setting, S3), resent to
  every live surface when the scale changes, with wp_viewporter offered beside it (see
  "Scale S1 (owner, 2026-12-17), as built").

Lines for CLAUDE.md's "Protocol support and known limits" (proposed; not edited):

- `zwp_pointer_constraints_v1` and `zwp_relative_pointer_manager_v1` (version 1 each)
  from 2026-12-16: unprivileged; a lock or confinement holds only while its surface has
  the pointer and its window the keyboard, and no grab, drag, grabbed popup, switcher,
  exclusive layer surface or session lock is up; a locked pointer sends only relative
  motion (no motion, no frame, no focus change); the cursor hint is honoured on unlock
  when it lies on the surface. Nested: relative motion is derived from absolute
  positions (known limit).
- `xdg_wm_dialog_v1` (version 1) from 2026-12-16: a shown modal dialog keeps keyboard
  focus from its parent (every focus path ends on the dialog, which is raised).
- `zxdg_exporter_v2` / `zxdg_importer_v2` (version 1) from 2026-12-16: an imported
  parent makes a window a dialog of it under the forced-floating rules; a parent change
  (also set_parent) applies at once.
- `wp_single_pixel_buffer_manager_v1`, `wp_content_type_v1` and
  `wp_fractional_scale_manager_v1` (version 1 each) from 2026-12-16: single-pixel
  buffers draw as a colour (stretched by wp_viewporter since Scale S1); the content type
  is kept, unused; the preferred scale is the output's (1 until Scale S1; since S1 the
  output's scale, resent on a change).

## Moving tiles (owner, 2026-12-16), as built

Asked by the owner: a mod+drag out of tiling should tile where it is let go, re-tiling
should not fly back to the old place, and mod+Shift+arrows should move the window, not
swap it. Proposed lines for CLAUDE.md, waiting for the owner's approval:

- A dragged tile drops at the pointer (M19c) in either default mode; the default mode
  only decides how new windows start. Supersedes "the floating default mode [is]
  unchanged" in M19c.
- mod+F on a floating window the user moved since it floated (a mouse move that had
  motion, or a keyboard move) tiles it at its centre by the drop rules (the cell there,
  its zone, 50:50, the minimum with the other axis); if it does not fit there it
  returns to its leaf as before. A window not moved still returns to its leaf, and
  tile-all is unchanged (lossless). Supersedes in part "Re-tiling returns the window to
  its leaf".
- mod+Shift+arrows move the focused tile one place that way (owner, after trying the
  first version): of every place it could take by splitting another tile 50:50 along
  that axis (side by side for left and right, stacked for up and down; before or after
  that tile), worked out with the window taken out of its leaf, the one whose centre
  moves the least that way (more than zero) wins; ties: the smallest move across, then
  the most recently focused tile. So it lands beside the nearest tile first and past it
  on the next press. Places where any tile would go under the minimum are skipped;
  nothing happens if none is left (the window never floats from a key). Focus stays on
  it. Supersedes "mod+Shift+arrows swap tiled windows" and "Swap exchanges the windows
  in two leaves" (the tree swap is removed).

## GTK theme (owner, 2026-12-17), as built

Plan: docs/gtk-theme-investigation.md, with the owner's answers (theme names; KDE's
server-decoration protocol; rounding and the outline for windows that draw their own
decorations; GNOME keys from the portal; GTK_USE_PORTAL and GDK_DEBUG for launched
apps; no gtk.css or dconf written; the install script; window chrome and the accent
only).

Probe (tools/gtk-theme/run-probe.sh: sash-wm's headless harness, a private D-Bus with a
stand-in portal, throwaway HOME and XDG folders, the memory GSettings backend; nothing
on the owner's display or buses), GTK 3.24.52 and 4.24.2 (Arch) and 3.24.49 and 4.18.6
(a debian:trixie container):

| Question | Found |
|---|---|
| GTK 3 and settings.ini | GSettings wins over settings.ini (Adwaita, `menu:close`) |
| GTK 3 and the portal | only with GTK_USE_PORTAL=1 (ReadAll `org.gnome.*`), live changes apply; GDK_DEBUG=portals has no effect on it |
| GTK 4.24 and the portal | reads GSettings unless GDK_DEBUG=portals (the investigation said the reverse) |
| GTK 4.18 (trixie) and the portal | reads the portal with or without the flag; GSettings only with no bus |
| Portal merge (xdg-desktop-portal) | ReadAll merges per key, the first backend of `sash;gtk` winning; Read falls through on NotFound; SettingChanged comes from every backend |
| GTK 4 with a dark colour scheme | 4.24 loads only `gtk-dark.css` of the theme, no fallback to `gtk.css`, so every theme has one; 4.18 goes by the theme name (the portal always sends the name matching the mode, so both come out right) |
| KDE server decoration, GTK 3 | the object after get_toplevel: request_mode(Server) for plain windows, request_mode(Client) for header-bar windows |
| KDE server decoration, GTK 4 | the object and request_mode(Server) before get_toplevel for plain windows (a pending mode is kept for the toplevel); header-bar windows create none |
| GTK 3 header bar height | 36 px: GTK 3 reserves a title and a subtitle line measured on a detached `label.subtitle` with no header-bar ancestor, so only an unscoped `label.subtitle` rule brings it to 34 (it would also shrink every other subtitle label in the app: not done, for the owner). GTK 4's is 34 |
| The themes on trixie (3.24.49, 4.18.6) | parse with 0 errors and draw the same chrome; the glyph SVGs need librsvg2-common (a Recommends of both GTKs) |

As built:

- sash-wm offers `org_kde_kwin_server_decoration_manager` (version 1, default mode
  Server), open to every client like xdg-decoration (`sash-wm/src/kde_decoration.rs`).
  Server mode gets Sash's bar; Client (and None) is honoured, because GTK draws its
  header bar whatever the answer (answering Server would give two bars). A mode asked
  before the toplevel exists is kept for it.
- Windows that draw their own decorations get the rounding (13) and the outline like
  every other window (MonitorLayout::shape); fullscreen stays square. The dim is
  unchanged: sash-wm cannot know where a client's header bar ends, so it dims the whole
  window as before (known limit).
- sash-theme holds the bar metrics (`BAR`, `WINDOW_RADIUS`), used by sash-wm's bar and the
  GTK themes, and the generator (`sash-theme/src/gtk.rs`): a pure function from the
  tokens to CSS. A template with `@@name@@` placeholders and no colour literal (tested)
  styles the header bar (bar tones focused and not, no border or shadow), the title
  (Manrope 13 px, 500 and 400), the window buttons (34 px, Sash's glyphs as SVGs, the 21 px
  hover squares, restore when maximized, the backdrop ink), the CSD window (radius 13, no
  shadow) and the accent (selection, focus outlines, suggested buttons, switches, checks
  and radios). It imports GTK's own Adwaita (GTK 3) or Default (GTK 4) first; everything
  else is GTK's.
- data/gtk/themes: Sash, Sash-dark and Sash-<accent>[-dark] for the 8 accents (teal is
  the plain name), each with gtk-3.0 and gtk-4.0 (`gtk.css`, `gtk-dark.css`), and
  Sash-common with the mode's chrome and the glyph SVGs. Generated by
  `SASH_WRITE_GTK_THEME=1 cargo test -p sash-theme -p sash-wm gtk`; tests fail when a
  committed file differs or a stale one is left. The glyph SVGs are compared with
  sash-wm's own glyph coverage at 30 px (mean difference under 6 of 255).
- sash-shell's portal backend answers `org.gnome.desktop.interface` `gtk-theme` and
  `font-name` (`Manrope <size x 0.75>`, PROPOSAL: 13 px is 9.75 pt) and
  `org.gnome.desktop.wm.preferences` `button-layout` (`close,maximize:`), following the
  appearance, the accent and the font size live (one SettingChanged per key that
  changed). Every other GNOME key comes from the gtk backend (tested with the real
  portal and a stand-in gtk backend on a private bus).
- sash_ui::apps gives launched apps GTK_USE_PORTAL=1 and GDK_DEBUG=portals unless the
  session sets them; never GTK_THEME.
- tools/install-sash.sh installs the themes into /usr/share/themes and Manrope with its
  licence into /usr/share/fonts/sash (every run).

Known limits: GTK 3 header bars are 36 px (see the table); the GTK body colours are Adwaita's (out of
scope); libadwaita apps ignore the theme (only the button layout reaches them); Flatpak
apps do not see /usr/share/themes; apps not started by Sash (a terminal's) read
GSettings unless they get the two variables.

## Stability fixes (owner, 2026-12-17)

The owner's report: kitty or Resonance sometimes does not open; a few seconds later the
shell stops answering (typing in the launcher does nothing), then the wallpaper and the
dock go white and the shell comes back; and sometimes kitty shows focus but takes no
typing.

### What the session log showed

`~/.local/state/ly-session.log` (sash-wm's stdout; no client text in it), 2026-12-17:
"client cut off: its unread events filled the buffer" for two apps at 12:57:58 and
12:57:59, the shell at 12:58:58 (restarted: the white flash), an app at 13:30:37, the
shell at 13:30:43, and the restarted shell again 21 s later (13:31:04). Every cut came
within a minute of the owner coming back (unlock after the screen was off) and starting
to work. No session pause (VT switch) is logged; the logged "switching VT vt=2" was a
switch to Sash's own VT. The headphones' media-key device ("WH-1000XM6 (AVRCP)") was
added before two of the episodes; sash-wm only applies the input settings to a new
device (backend/drm/input.rs), so it is not the cause in sash-wm. The machine's mouse is
a "Pulsar 8K" (up to 8000 reports a second).

### Cause found: the unread-event buffer was tiny for a fast mouse

- sash-wm flushes clients after every event loop iteration (server.rs), so with a
  high-rate mouse each pointer motion (wl_pointer.motion and frame, 28 bytes) is its own
  `sendmsg`. A Unix stream socket charges each write its kernel overhead: measured on the
  development machine, a socketpair takes 278 writes of 28 bytes (7.8 KB) before
  `EAGAIN`, against 180 KB in 4 KiB writes.
- wayland-backend then kept at most 4096 more bytes and cut the client off. So a client
  under the pointer was cut after about 420 motions without reading: about 50 ms at
  8000 Hz, 0.4 s at 1000 Hz.
- New windows open at the pointer (M19b), so a starting app (kitty, Resonance) has the
  pointer over it while it loads fonts and shaders: cut off, it exits ("it does not
  open"). The shell has the pointer over its wallpaper, dock or launcher almost always;
  any moment it is busy (a launch, icons, the restart's wallpaper decode) was enough.
  The restarted shell, loading everything again, was cut again.
- Fix: the per-client buffer is 1 MiB (limits.rs `EVENT_BUFFER`, set with
  `set_default_max_buffer_size`; wayland-server's `libwayland_1_23` feature. wayland-sys
  was already in sash-wm's tree through winit, so the crate list is unchanged:
  `cargo tree -p sash-wm -e normal,build` gives the same crates before and after;
  Cargo.lock only gains the direct dependency line). That is several seconds of the
  fastest mouse; the buffer grows only as needed and a client that never reads is still
  cut off (`a_client_that_never_reads_is_cut_off_without_stalling_the_others` passes).
  The owner-listed constant changed from 4096 to 1 MiB: for the owner to confirm.
- Test: `tests::limits::a_client_busy_for_a_moment_under_a_fast_mouse_is_not_cut_off`
  (3000 motions, each flushed alone, while the client reads nothing; then it reads them
  all). It fails with the old 4096 (checked) and passes with 1 MiB.

### Shell: a launch no longer syncs a file on the main loop

`start_app_from` saved the recents with `sync_all` on the shell's main thread at every
launch; a slow disk could hold the loop. The recents are now written by a writer thread
(recents.rs `Saver`, writes in order, errors to stderr). Not shown to be a cause; removed
because it is the one blocking write on the launch path.

### Diagnostics added

- Cut-off line (clients.rs): who it was (`sash-shell (pid N)`, or `app (pid N)` from the
  socket's credentials), the bytes it left unread in the socket (`unread_by_client`;
  near the socket's size means it stopped reading, few means malformed data) and the
  requests sash-wm had not read, and what sash-wm sent it in the last 2 s and since it
  connected: pointer events, keys, frames shown (traffic.rs). Never contents.
- Rate warning (traffic.rs): more than 10 000 counted events in one second to one
  client is logged, at most once a minute per client (above any input device: a loop).
- Keyboard focus (windows.rs): when the kind of holder changes (a window, a layer
  surface, the lock screen, a popup, nothing), one info line with the modifiers Smithay
  holds as pressed and the number of keys held. A "focused but cannot type" moment then
  shows whether the keyboard was on a window and whether Ctrl, Alt or Super were stuck.
- The shell's stall watchdog (sash-ui stall.rs, turned on in sash-shell's main): a
  main-loop dispatch busy for more than 500 ms writes one line while it is still stuck
  (so a stall that ends in a cut-off is logged) and one when it ends, naming the phase:
  the event kind (an `Event` variant; for timers and wakes the shell's tag number, listed
  as the `*_TIMER` and `*_WAKE` constants in sash-shell/src/shell.rs and shell/*.rs),
  commands, drawing or an animation frame. Waiting for events does not count.
- The shell's stderr: ly sends a session's stdout to the log and its stderr to the VT,
  so the shell's errors were lost. sash-wm now starts the shell with its stderr on
  sash-wm's stdout (shell_process.rs): the shell's lines are in the session log.

### Still unexplained

- Kitty focused but taking no keys: not reproduced. sash-wm sets the xdg activated
  state from the same focus it gives the keyboard (sync_keyboard_focus), takes no
  keyboard grabs, and the window and workspace switchers end on the release of their
  modifier at every key event. Candidates left: a modifier Smithay still holds as
  pressed (a release lost while sash-wm was blocked: the 12:56:43 "screen on" modeset
  held the main loop about 9 s before the connector came back), or kitty itself. The
  new "keyboard focus moved" lines say which.
- Why the shell or an app was busy at each cut: the watchdog and the cut-off line will
  say next time.
- Not fixed, for the owner: at 12:57:09 the display came back without the mode in use
  and sash-wm switched to 5120x1440@60 (it had run at 240); nothing in the log shows it
  going back to 240 afterwards.

### What the owner can do next time

After an episode, copy `~/.local/state/ly-session.log` and note the time. Look for
`client cut off` (who, `unread_by_client`, the counts), `sash-shell: main loop stalled`
and `stall watchdog` lines just before it, `more than 10000 events`, and, for typing
that does not arrive, the last `keyboard focus moved` line before it (`to="a window"`
with `ctrl`, `alt` or `logo` true means a stuck modifier: pressing and releasing that
key frees it).

## Explicit sync (owner, 2026-12-17), as built

The owner saw the Claude desktop app (Electron, native Wayland, GPU process) and
sometimes the right side of the dock flicker under Sash on an NVIDIA card (driver
620.85.02), never under Hyprland. NVIDIA's driver relies on explicit sync; without
it sash-wm could sample a buffer the client's GPU was still drawing. The dock is CPU
drawn, but its glass blurs what lies below it, so a GPU window under it may reach it
through the blur (not confirmed: the owner can tell by turning glass off).

- `sash-wm/src/syncobj.rs`: `wp_linux_drm_syncobj_manager_v1` v1 through Smithay's
  `DrmSyncobjState`, created by the DRM backend on its device when
  `supports_syncobj_eventfd` holds (logged either way); bind counted like every global.
- Every surface gets a pre-commit hook: a commit with a new dmabuf is blocked until its
  acquire point is signalled (`DrmSyncPoint::generate_blocker`, an eventfd source in the
  loop), or, with no acquire point, until the dmabuf is readable
  (`Dmabuf::generate_blocker(READ)`, implicit sync); the client's commits apply when the
  wait ends (`blocker_cleared`).
- Test: tests::protocols::explicit_sync_is_offered_only_with_a_drm_device (the headless
  harness has no DRM device). The hardware path is checked by the owner by use: the
  log says "explicit sync offered" at login.

## Scale S1 (owner, 2026-12-17), as built

Step S1 of docs/display-workspaces-investigation.md, "2. Scale (fractional)": sash-wm
only; sash-ui and the first-party apps are not changed (S2), so they look soft at 1.25,
1.5 and 1.75 (they draw at the integer scale, 2, and are scaled down). There is no
setting yet (S3).

- **The scale.** The output has one of 1, 1.25, 1.5, 1.75, 2 (`output::SCALES`). Until
  S3 it is 1; in debug builds `SASH_DEBUG_SCALE` chooses it at startup (both backends;
  anything else is ignored with a log line). The variable is not compiled into release
  builds: tools/check-release.sh lists it with the other debug markers and checks the
  debug build has it. Whole scales stay Smithay `Scale::Integer` (scale 1 is what it was);
  the others are `Scale::Fractional`. `Sash::set_output_scale` sets it, lays out again on
  the new logical size, resends every surface its preferred scale and reloads the cursor
  images (S3 will call it).
- **Globals.** wp_viewporter (version 1) is now offered to every client, beside
  wp_fractional_scale_manager_v1 (already offered at 1), counted like every global
  (limits.rs). Smithay's commit handler checks viewports (`ensure_viewport_valid`) and
  its surface elements draw the source crop at the destination size.
- **What clients are told.** The fractional-scale object's preferred scale (120ths) when
  it is made and again on a change, to every live surface (a weak list in
  surface_hints.rs). wl_output.scale is the ceiling (Smithay's integer scale: 2 at 1.25,
  1.5 and 1.75), and every new wl_surface of version 6 or later gets
  wl_surface.preferred_buffer_scale with it (sent only when it is not 1), so a client that
  knows only integer scales draws at 2 and is scaled down.
- **The logical output.** round(physical / scale) on each axis (halves up): 5120 x 1440
  is 4096 x 1152 at 1.25, 3413 x 960 at 1.5, 2926 x 823 at 1.75, 2560 x 720 at 2. The
  layout, the pointer clamp (both backends) and the lock surface use it; Smithay's own
  output geometry (which rounds up: 3414 at 1.5) is no longer used for them.
- **Exact coverage.** `layout::gaps::Px` maps absolute logical edges to physical pixels
  for the output: its outer edges pinned to 0 and the physical size, every other edge
  measured from the nearer output edge (the `map_edge` rule a window frame uses inside
  itself). Plain rounding would put 2926 x 1.75 at 5121, one pixel past the screen. Tile
  and snap cells, floating and maximized frames, the snap preview, the fullscreen
  backdrop, the switcher previews, window screenshots and the origins of layer surfaces
  (at rest), popups, the lock surface, the drag icon and X11 override-redirect windows all
  go through it, so a dock anchored to the bottom ends on the last row. At scale 1 (and 2
  on even sizes) it is the plain rounding: scale 1 is pixel-identical (every golden at 1
  unchanged). Tests: every scale at 5120 x 1440, 3440 x 1440, 3840 x 2160, 2560 x 1440,
  1920 x 1080 (outer edges on 0 and the physical size, every edge within a pixel of exact
  and monotonic, a split covering the output exactly), the two 175% cases named
  (5120 -> 2926, 3440 -> 1966), and plain rounding equal to the pinned map at 1 and 2.
- **Client buffers.** A still window's buffer is drawn into its frame's physical client
  rectangle: Smithay draws it round(w x scale) wide, which can be one or two pixels off
  (each edge rounded on its own, plus an edge placed from the output's far edge); it is
  scaled by that much about the client area's corner (the existing "newest buffer scaled
  to the drawn rectangle" path, `RescaleRenderElement`), only when the client is at the
  size it was given (a buffer still at an old size is drawn as it is, clipped) and only up
  to 2 px (FILL_SLACK). The factor is exactly 1 at scale 1 and 2. The brief said "off by
  at most one pixel"; 2 px is routine at 1.25 to 1.75 (at 1.5 Smithay draws 246 rows into
  a 244-row client rectangle), so a fractional-scale client's buffer is resampled by up
  to 2 px on most decorated windows there (for the owner to confirm).
- **Rounded masks.** The mask maps texture coordinates over the whole texture (its size
  from the surface's texture), so a viewport source crop (or a crop of a kept ghost
  texture) is masked where it is drawn; before, it assumed the source started at the
  buffer's origin.
- **The outline (owner default proposed):** one physical pixel at every scale (was 1
  logical px x scale: 1.5 px at 1.5, 2 px at 2). The client still sits inside the
  1 logical px border band (frame.map), so where the band is wider than a pixel (1.5,
  1.75, 2) the rest of it is filled with the bar's tone under the outline (a new
  `Piece::Band`, drawn only there). Edges therefore show a 1 px outline and a 1 px
  bar-tone line at 2. The x1.5 and x2 decoration goldens changed for this and for the
  client filling its rectangle; x1.25 and x1.75 are new (all ten looked at). Square
  windows (those that draw their own decorations, and every window when the shaders are
  missing) follow the same rule: each outline strip draws its outermost physical pixel
  in the outline and the rest in the bar's tone (`Piece::Outline` carries its side).
  Pixel-identical at 1.
- **Blur slots** use the same pinned map as the surface over them (a dock's glass never
  sits a pixel off its panel); a gliding dock keeps plain rounding for both.
- **Blur** was already at the physical scale (sigma x scale, the output's physical
  size); the passes now run at the output's scale. Titles and glyphs were already drawn
  at 13 x scale through the frame.
- **The cursor.** Loaded for `cursor.size` x scale, rounded up (24: 24, 30, 36, 42, 48);
  the theme's file size picked is that size, else the next larger one, else the largest
  (the existing test's cases are unchanged; at 1.75, 48 drawn at 42). The image is drawn
  at that pixel size (scaled from the file's nominal size) with its hotspot scaled alike;
  the built-in arrow is scaled by the scale. The largest, 48 at 2, is 96 px: within the
  256 x 256 cursor plane. Client cursor surfaces are Smithay surfaces at the scale.
- **The debug offscreen capture and screenshots** render at the output's scale into the
  physical size; a window shot is cut at the window's physical frame.
- **Hit-testing and resize zones** stay logical (pointer positions are logical);
  a test checks the same parts at the same logical points at every scale.
- **Tests added.** layout/gaps.rs (coverage, the 175% cases, identity at 1 and 2);
  output.rs (the scale on a mode change, the debug variable's values); cursor_theme.rs
  (sizes per scale); tests/scale.rs (the logical output and the pointer clamp at every
  scale; wl_output.scale 2 and preferred scale 180 at 1.5, 150 and 120 after a change;
  hit-testing and zones at every scale; GPU: a buffer one or two pixels off its frame
  fills it with no seam at 1.25, 1.5, 1.75, and a viewport crop of a larger buffer is
  masked like a whole buffer at 1 and 1.5, each with a mutation check made by hand);
  tests/look.rs (contact sheets at 1.25 and 1.75 too).
- **Known limits.** sash-ui surfaces are soft until S2. Clients without fractional-scale
  are soft at 1.25 to 1.75 (as on every compositor). The cursor surface's origin is a
  whole logical pixel (the pointer can be between them at a fractional scale). A layer
  surface gliding (the dock hiding) is placed by plain rounding until it rests. The
  closing (ghost) animation of a cropped surface masks by the kept texture's size.
  Render time at 1.5 with 10 windows (5120 x 1440) is not measured yet. Linear filtering
  reads one texel past a viewport crop's edge when it is scaled (Smithay's renderer).
  X11 apps are soft above scale 1 (Xwayland at scale 1 only). A region screenshot's
  picture is physical while the shell's selector is logical (S2). A full-output surface
  is drawn round(logical x scale) wide, which can be a pixel short of the physical edge
  at 1.75 on some widths (1280 for one); none of the five tested sizes is. The cursor
  now loads the next larger theme size and scales it down (before: the nearest); at
  scale 1 that differs only when the theme lacks size 24. The rounded-mask goldens
  (src/tests/fixtures/rounded) stay at 1, 1.5 and 2.

Proposed lines for CLAUDE.md (not edited):

- "Protocol support and known limits": `wp_viewporter` (version 1) from Scale S1
  (2026-12-17), open to every client; `wp_fractional_scale_manager_v1` sends the output's
  scale (1, 1.25, 1.5, 1.75 or 2) and resends it on a change; wl_output.scale and
  wl_surface.preferred_buffer_scale carry its ceiling. Replaces "(the output's scale,
  1)" and "1 x 1 without a viewporter, which sash-wm does not offer".
- "Gaps and geometry (M18a, owner)": the output's logical size is round(physical /
  scale); its outer edges are pinned to 0 and the physical size and every other absolute
  edge is placed from the nearer output edge, so coverage is exact at every scale.
- "Theme, decorations and focus (M18b, owner)": the outline is one physical pixel at every
  scale; where the 1 logical px border band is wider, the rest is the bar's tone (owner
  to confirm).
- "Debug-only tools": SASH_DEBUG_SCALE (1, 1.25, 1.5, 1.75, 2) chooses the output scale
  in debug builds until the setting exists; tools/check-release.sh proves it absent from
  release builds.


## Scale S2 (owner, 2026-12-19), as built

Step S2 of docs/display-workspaces-investigation.md, "2. Scale (fractional)": sash-ui and
the first-party apps draw at the output's exact scale.

- **The protocols.** sash-ui's runtime binds wp_fractional_scale_manager_v1 and
  wp_viewporter (sash-ui/src/app/scaling.rs; both from the wayland-protocols crate SCTK
  already re-exports, no new dependency). Every surface it makes (windows, popups, layer
  surfaces, the lock surface; the greeter is one of these) gets a fractional-scale object
  and a viewport before its first commit. The buffer is round(logical x scale) on each
  axis, each edge rounded on its own with halves up (the same rule as sash-wm's frames:
  2926 x 1.75 is 5121, 343 x 101 at 1.75 is 600 x 177), the viewport's destination the
  logical size, the buffer scale 1. Only when both globals are there; otherwise the old
  integer path (wl_surface.preferred_buffer_scale and set_buffer_scale) is kept.
- **The contract (sash-ui's API).** Everything between an app and the runtime stays in
  logical pixels: `Event::Configured` sizes, `Ctl::damage`, `Ctl::resize`, pointer input,
  popup anchors and blur regions (sash_blur_v1 is in surface-local logical pixels). Only
  the canvas handed to `App::draw` is in buffer pixels, carrying the scale
  (`Canvas::with_scale`); `Ui::draw` already draws from `canvas.scale()`. Damage is turned
  into buffer pixels by the runtime, outward (floor left and top, ceil right and bottom;
  the identity at 1). `Ctl::scale(surface)` gives the scale for what an app makes ahead of
  drawing (thumbnails, drag pictures). Apps' trees stay at Ui scale 1 in production.
- **A change of scale** (sash-wm's preferred scale changing) drops the surface's
  buffers, sends `Configured` again with the same logical size and draws it whole at the
  new scale.
- **Drag pictures** (`DragIcon`) carry an f64 scale: whole scales keep set_buffer_scale,
  fractional ones a viewport at the logical size.
- **Integer-scale assumptions found and fixed.** Files' and the desktop's drag pictures
  used `ceil(scale)` (2 at 1.25 to 1.75); Files' thumbnails were keyed by the tree's scale
  (1 under the runtime: soft at every scale above 1) and now by the drawn scale; a
  thumbnail a pixel or two off its place was not shown at all (`ThumbPicture`) and is now
  scaled to cover it (one cached copy). The desktop's damage was in device pixels and is
  now logical. The shell's wallpaper was loaded at the surface's size and is now loaded at
  its buffer size (`wallpaper_px`), as are the lock screen's picture and its glass (the
  lock screen draws the picture only when it matches its canvas); the stand-in gradient
  fills the canvas. Seven apps multiplied their blur region by the scale (wrong once
  sizes are logical); they now ask for their logical size. sash-wm's nested backend kept
  its damage tracker's scale after a live change (fixed: it is made again when the
  output's scale differs).
- **Goldens.** New: sash-ui panels and widgets at 1.25 and 1.75 (dark and light), Settings'
  Displays page at 1.25 and 1.75 drawn the way the runtime draws it (all looked at). The
  goldens at 1, 1.5 and 2 are unchanged. A test proves a tree at scale 1 on a scaled
  canvas draws the same pixels as a tree set to the scale, with logical damage.
- **Tests (sash-wm, tests/ui_scale.rs).** Through the real runtime against the harness: a
  panel at every scale (buffer, viewport destination, buffer scale 1, logical
  `Configured`, the canvas's size and scale); a live change through 1.25, 1.75, 2, 1.5
  and 1; a window at 1.25 and 1.75 and a popup at 1.75 (233 x 144 -> 408 x 252), which a
  live change dismisses like any output resize (M7, not reactive) and which opens again
  at the new scale; a tiled window across live changes (its tile follows the new logical
  output); a drag picture at 1.75 (126 px, viewport 72) and 2 (buffer scale 2). The real
  shell started at 1.75 with a PNG wallpaper, changed to 1.25 through `monitor.scale`,
  then locked: every layer surface and the lock surface commit round(destination x
  scale), and the wallpaper fills its whole buffer at both scales (a mutation, the
  picture made at the logical size, fails it).
- **Known limits.** Decorated windows are still resampled by up to 2 px (S1's
  FILL_SLACK). A full-output surface can be a pixel short of the far edge at 1.75 on some
  widths (S1). sash-ui's test-only panel runtime (`sash_ui::panel`) stays at scale 1. The
  integer fallback is kept but not tested against a compositor without the protocols.
  X11 apps stay soft above 1. Not looked at on hardware: a live change on DRM (the arrow
  and the cursor plane's image are reloaded by set_output_scale; titles are cached per
  scale).

## Scale S3 (owner, 2026-12-19), as built

- **The setting.** `monitor.scale` (1, 1.25, 1.5, 1.75 or 2; default 1), under
  "monitors" on the closed list. sash-wm sends the scale in use with the monitor's keys
  (display_mode::KEYS, so at bind too); Settings sets it. Anything but those five texts is
  refused (invalid value); only Settings may set it (the shell gets read-only).
- **Live, on trial.** A new scale applies at once (`set_output_scale`: the layout on the
  new logical size, every client's preferred scale, the cursor) and goes on the mode
  change's trial: `monitor.trial` "on", Keep and Go back, back by itself after 15 s, with or
  without Settings. A second scale during the trial still goes back to the scale before
  the first; the scale in use set again is saved at once with no trial. One trial covers
  both: a mode and a scale tried together are kept or reverted together (each back to its
  own kept value). Nested (no modes) the scale still changes.
- **Saved** only when kept, as `monitor.scale=` in the state file (beside
  `monitor.mode=`), read back strictly (garbage ignored). At startup the settings load
  applies it before any client connects; in debug builds SASH_DEBUG_SCALE, when set, still
  wins (it stays out of release builds; tools/check-release.sh unchanged). The login
  screen reads no settings and stays at 1.
- **Settings.** Displays has a Scale row ("Size of text and controls"), a dropdown of
  100%, 125%, 150%, 175% and 200% in place of "Not available"; a choice sends
  `monitor.scale` and leaves the keyboard on the dropdown; the trial question takes the
  arrangement card's place as for a mode. A dropdown, not a segmented control:
  docs/design.md makes a choice of more than three values a dropdown, and mockup 44 shows
  Scale as one (for the owner to confirm).
- **Tests.** tests/display_modes.rs: validation and read-only; a trial that goes back by
  itself (1.5 then 1.75 back to 1, the output's logical size each time); revert; keep
  (saved, the timer no longer goes back); a joint mode and scale trial reverted and kept
  together; nested; the state file. look.rs: the Scale dropdown (a golden with its menu
  open, it sends the key, focus back on the dropdown, the trial question), the tab order
  with Scale, and the Displays goldens re-blessed for the new row (looked at).
- **Known limits.** A refused `monitor.scale` (no output) leaves Settings showing the
  choice until sash-wm next sends the scale. Not looked at on hardware: what a window
  shows in the frames between a change and its client's buffer at the new scale (S1 draws
  a buffer at an old size as it is, clipped).

## Orientation (owner, 2026-12-19), as built

docs/display-workspaces-investigation.md, section 3, in one step.

- **The setting.** `monitor.transform` (`normal`, `90`, `180`, `270`; default `normal`),
  under "monitors" on the closed list. sash-wm sends the transform in use with the
  monitor's keys (display_mode::KEYS, so at bind too); only Settings may set it (the
  shell gets read-only); anything but the four texts is refused (invalid value). No
  mirrored transforms.
- **Live, on trial.** A new transform applies at once (`set_output_transform`: the
  output's transform, sent to clients as wl_output.transform; the layout on the swapped
  logical size; layer surfaces placed again and configured; a pointer left outside moved
  inside as a refresh, never a real motion) and joins the mode and scale trial (one
  `Trial` with a mode, a scale and a transform part): `monitor.trial` "on", Keep and Go
  back, back by itself after 15 s. A transform and a scale (or a mode) tried together are
  kept or reverted together. Nested the transform still changes.
- **Saved** only when kept, as `monitor.transform=` in the state file, read back strictly;
  applied at startup with the kept scale (`apply_kept_monitor`) before any client
  connects. The login screen reads no settings and stays upright.
- **Upright everywhere but the last step.** `output::physical_size` is now the upright
  size (the mode's, width and height swapped for 90 and 270; `output::mode_size` is the
  mode as scanned out). The layout (round(upright / scale), outer edges pinned: exact
  coverage at every scale and transform), every render element and every offscreen pass
  use it, so sash-wm's own shaders need no change: the rounded mask and the shape program
  work in element space (texture and element coordinates), the blur draws what is below
  into an upright scratch of the upright size (it never reads the framebuffer), titles,
  bars, the snap preview, the switchers' previews, the dim and the cursor are elements.
  Only the frame is turned: the DRM compositor and the damage trackers render with the
  inverse of the output's transform (Smithay). The nested window's tracker composes the
  turn with its vertical flip (as matrices). Screenshots, the debug capture, the
  recorder's pictures and screen capture draw at the upright size with no transform, so
  they come out upright (a portrait output gives a portrait picture; capture sessions
  send the new size as buffer constraints).
- **Input.** Relative motion is unchanged (it moves in the upright layout). Absolute
  positions (tablets, the nested window, a VM's pointer) point at the panel as scanned
  out: `pointer_moved_on_panel` turns the device's fraction of the panel into the upright
  output by the output's transform (`output::absolute_to_logical`), kept inside.
- **The cursor plane.** Kept: Smithay's DRM compositor renders the cursor element into
  the cursor plane's buffer with the output's transform and places the plane itself (no
  KMS plane rotation is asked for); when that copy fails the cursor is composited, as
  before. Not seen on the owner's NVIDIA card yet.
- **Settings.** Displays has an Orientation dropdown (Landscape, Portrait, Landscape
  flipped, Portrait flipped; PROPOSAL wording in docs/design.md) in place of "Not
  available"; a choice sends `monitor.transform`, leaves the keyboard on the dropdown,
  and the trial question takes the arrangement card's place. The drawing keeps the
  panel's own shape.
- **Which way.** Portrait (`90`) draws the picture turned a quarter counter-clockwise on
  the panel (the upright top along the panel's left edge), the wl_output convention:
  it is for a monitor turned a quarter clockwise. Portrait flipped is the other way.
- **Tests.** tests/orientation.rs: the logical output and its pinned edges at every
  transform x scale x six resolutions; three tiles with exact 13/8 gaps at every
  transform at 1, 1.5 and 2; a click at panel points lands on the window there (by hand
  at 800 x 600); a bottom panel (the dock's place) configured as wide as the turned
  output and the usable area below it; the trial (refused values, read-only for the
  shell, back by itself, revert, keep and saved, with the scale together); nested; the
  state file read back and applied; the pointer kept inside. output.rs and winit.rs unit
  tests. gpu.rs: `gpu_orientation_turns_only_the_frame` (at each transform the upright
  picture against the CPU reference, the panel's frame through a tracker made from the
  output against the upright picture turned back pixel by pixel (worst difference 0 at
  1, also at 1.5), a screenshot equal to the upright picture, and a panel pixel showing a
  window hit by the absolute pointer path, the nested window's tracker (rows read bottom
  up) showing the same panel, and at 90 a frame drawn with a kept tracker after a hover
  equal to a whole new frame) and `gpu_orientation_blur_turns_with_the_frame` (worst 1). Settings: an Orientation golden with its menu open, each choice sends its
  value, the tab order, and the Displays goldens re-blessed for the new row.
- **Also fixed.** An output size change (mode, scale or transform) now configures layer
  surfaces whose size changed (`set_layout_area` calls `update_layers`); before, a layer
  surface kept its old size until a commit of its own.
- **Known limits.** The DRM cursor plane under rotation is unverified on hardware; the
  nested window's turned frame is checked offscreen only, not by eye. Clients are not asked to draw pre-rotated (preferred buffer transform stays
  normal, so rounded masks keep working; buffer-transformed windows stay square, as
  before). The login screen stays upright. The 640 x 360 usable-area floor is not turned:
  a portrait output under 640 logical px wide (1080 px at 200%) reserves no exclusive zone
  (the dock overlaps windows). X11 apps see the turned size through Xwayland's own output
  handling (not looked at). The Settings drawing does not turn.

## Screen sharing (owner, 2026-12-17), as built

docs/capture-x11-investigation.md, section 3, option A, as approved in CLAUDE.md
("Screenshots, X11 apps and screen sharing"): ext-image-copy-capture-v1 for the shell
only; the shell serves ScreenCast and produces the stream; a picker every time; a dock
indicator with Stop.

- **The stream** (`sash-shell/src/cast_stream.rs`, the pipewire crate 0.10.1 with its
  sys crates; trixie builds need libpipewire-0.3-dev, libspa-0.2-dev and libclang-dev).
  Behind the trait `sash_shell::screencast::Producer` (open a stream for a cast and get
  its node id; a frame; close):
  - `PipeWireProducer`: connected at the shell's start to the session's PipeWire, on a
    thread of its own running PipeWire's loop (commands through PipeWire's channel; the
    node id comes back through a callback that wakes the shell's calloop loop). None
    reachable: `Unavailable`, under which a Start fails at once (response 2) and no
    picker is shown, so nobody is asked to choose what cannot be shared.
  - One driving output stream per cast, media class Video/Source, raw BGRA or BGRx at
    the capture's size, a variable rate up to 60 fps; PipeWire allocates the buffers
    (memfd, mapped; 2 to 8, 4 preferred, one block of stride x height). The node id is
    answered once the stream is ready (paused); an error answers no node. Only the
    newest frame per cast waits for the PipeWire thread (a slow thread skips frames,
    never queues them); each is copied into a free buffer and queued, and with none
    free the frame is skipped. A new size renegotiates the format (that frame is
    skipped). PipeWire going away ends every stream.
  - `FakeProducer` (tests: node 100 + the cast's id, a log of what it was given).
  - The licence of target-lexicon (build time, through system-deps), "Apache-2.0 WITH
    LLVM-exception", was added to deny.toml's allow list with the owner's approval.
- **sash-wm** (`sash-wm/src/image_capture.rs`, self-contained; it reuses the screenshot
  path's offscreen render, `screenshot::take`):
  - `ext_image_copy_capture_manager_v1`, `ext_output_image_capture_source_manager_v1`
    and `ext_foreign_toplevel_image_capture_source_manager_v1`, version 1 each, visible
    only to the shell's role (`trust::shell_only`, counted binds). Binding by guessing
    fails for everyone else.
  - Sources: the output (what Print's screenshot of the screen shows, without the
    cursor), and a window from
    the shell's window list handle (its visible rectangle with its bar and rounded
    corners, alone, never what covers it; clipped to the output). A handle of a window
    that is gone gives a stopped session.
  - Buffers: shm only, ARGB8888 and XRGB8888 (dmabuf later). Constraints are the
    source's size; a size change re-sends them and fails a waiting frame with
    `buffer_constraints`.
  - Frames: a capture waits until something changed since the last frame was sent (the
    output was drawn); then it is drawn at the next frame, so a still screen gives 0
    frames and idle stays at 0. Damage is the whole buffer (per-region damage later),
    transform normal, presentation time the render time.
  - While the session is locked (or being locked) no frame is sent: captures wait and
    continue after unlocking; the lock screen is never captured.
  - Cursor sessions (`get_pointer_cursor_session`) are accepted as the protocol wants
    and their capture session is stopped at once: the pointer is never captured.
  - Limits: 8 live sessions (more are stopped at once). Protocol errors as the XML says
    (`invalid_option`, `duplicate_session`, `duplicate_frame`, `already_captured`,
    `no_buffer`, `invalid_buffer_damage`).
  - sash_shell_v1 version 18: the `capture_sessions(count)` event, sent at bind and on
    every change, drives the dock's indicator, so a bug in the shell's portal code
    cannot hide a live capture (the shell is still the only capturer).
  - A window that closes stops its sessions; the shell's connection closing ends every
    session (so a shell crash ends every stream). Contents are never logged or recorded.
- **sash-ui** (`sash-ui/src/app/capture.rs`): `Ctl::start_capture(id, CaptureSource)`,
  `Ctl::stop_capture(id)`, `Ctl::can_capture()`; `ShellEvent::CaptureFrame` (B, G, R, A
  rows, no padding), `CaptureStopped` and `CaptureSessions`. One shm pool per capture,
  the next frame asked as soon as one is ready (sash-wm paces them); at most 8 captures.
- **sash-shell**:
  - `screencast.rs`: `org.freedesktop.impl.portal.ScreenCast` version 5 on the shell's
    portal connection, answering only the owner of org.freedesktop.portal.Desktop (as
    Access and Screenshot). AvailableSourceTypes monitor and window, AvailableCursorModes
    hidden only. CreateSession, SelectSources, Start; a Session object with Close and
    the Closed signal (sent when the shell ends a cast). At most 8 sessions. Restore
    tokens and `persist_mode` are not honoured: every Start asks. Start answers
    `streams` with the node id, the size, the source type and (monitor) the position.
  - `cast_picker.rs` and `shell/cast.rs`: the picker on a full-screen overlay
    ("cast-picker", the keyboard), one at a time, in order; Share starts the capture;
    the first frame opens the stream and its node answers the portal; a window that
    closes, Stop in the dock, or the app closing its session ends the capture, the
    stream and the session. Locking cancels the pickers waiting; streams stay (no
    frames while locked).
  - The dock's indicator and its menu (dock.rs, menu.rs; docs/design.md, "SCREEN
    SHARING").
  - `data/sash.portal` and `data/sash-portals.conf` list ScreenCast (Sash only).
  - The dock is held shown while sharing (owner, 2026-12-17), also with `dock.autohide`
    on, so the indicator stays in sight; over a fullscreen window it stays hidden
    (sash-wm never shows the dock there), and the indicator shows again when the
    fullscreen ends.
  - The picker offers only windows shown now (not minimized, on the shown workspace):
    sash-wm draws nothing of a hidden window, so its first frame (which opens the
    stream) would never come. A shared window minimized later stalls its stream until
    shown again. The asking app shows by its installed entry's name when its id names
    one, else by its id.
- **Settings > Privacy, "Screen recording"**: "Ask every time", "The dock shows what
  is shared, with Stop". The list of apps sharing now, with Stop (the investigation's
  proposal), is not built: Settings has no way to learn the shell's casts (it would
  need a relay through sash-wm); the dock has the list.
- **Tests**: sash-wm `tests::capture` (only the shell may capture; an output frame's
  pixels and the count events; a still screen draws nothing; a window captured alone;
  frames wait while locked; a buffer that does not fit; the protocol errors; cursor
  sessions stop; these hand stand-in pictures in, with whole-buffer damage) plus
  `gpu_capture_draws_the_screen` (ignored without a GPU; passed on the development
  host: image_capture::serve with a real GLES renderer, a red window's colour in the
  frame), `tests::screen_sharing` (the real shell with a bus-free portal and
  the fake producer: Escape cancels; Share answers with the node and the first frame's
  pixels; the indicator's menu stops the cast and the indicator goes; a shared window
  closing ends its cast; the app ending its session ends the capture; with no producer
  a Start fails with no picker; the hiding dock comes out while sharing and hides
  after). sash-shell: the D-Bus backend over a private p2p
  socket (Cancel is 1, a session starts once, closing a request cancels, Share answers
  with the stream, the shell ending a cast emits Closed, the cap, no client text in
  Debug), the picker's keyboard and names, goldens of the picker (dark and light at 1,
  dark at 1.5 and 2) and of the dock with the indicator (dark and light); the stream's
  format and buffer pods; and `a_private_pipewire_gets_a_node` (ignored: it starts a
  private pipewire daemon with a throwaway configuration and runtime folder, killed by
  its recorded PID; the producer connects to its socket, a cast gets a node id, frames
  of two sizes and a close go through). No test reaches the session's PipeWire.
- **Not built**: dmabuf; per-region damage; restore
  tokens; a preview in the picker; "Include the pointer"; the Settings list of apps
  sharing now; a test of frames reaching a consumer (a private daemon has no session
  manager to link one); measurements (frame time with a 5120x1440 capture at 30 and 60
  fps, the shell's CPU: on hardware).

## Quick settings lists and cover (owner, 2026-12-17), as built

- The Now playing card's cover is cut to radius 8 (PROPOSAL in docs/design.md, the
  radius rule at 34). It is drawn as a container picture (`PictureSource`), so sash-ui
  cuts it with the same rounded-rectangle code as the rest of the panel. The lock screen's
  art is unchanged: it was already rounded (13, at other sizes).
- The Wi-Fi and Bluetooth lists from mockup 50 (values in docs/design.md, "QUICK
  SETTINGS LISTS (mockup 50)", a PROPOSAL block): sash-shell/src/popover/lists.rs (the
  pages, their state and actions) and popover/glyphs.rs (signal arcs, lock, busy, cable
  and the device glyphs as SVG masks, tinted by the theme). The Wi-Fi and Bluetooth
  tiles get an arrow (a second target); the arrow opens the page, and Back or Escape
  return with the focus on the arrow.
- The shell sends the requests to the existing system thread: Wi-Fi Scan, Join (with an
  optional password, a `Secret`), Disconnect; Bluetooth Discover, Connect, Disconnect,
  Pair and Answer (the pairing agent). `Joined`, `DeviceDone`, `Paired` and `PairAsk`,
  which the shell used to drop, now go to the open popover. No new D-Bus code was
  needed. The states are read again every 3 s while quick settings is open (WIFI_POLL).
  The search stops on Back, on closing, or after DISCOVERY_LIMIT (120 s).
- Client text: SSIDs and device names go into the tree only as client text. Rows are
  keyed by the SSID bytes or a `DeviceId`; neither prints. The typed password lives in
  the field and in `Lists::typed`, which are cleared when the row closes or a join
  starts. A test checks that the tree, its semantics and the requests never print the
  password or a network's name.
- Height: the page is 377 x 490 like the panel. An open row makes it grow upward
  (567 with the mockup's networks), up to `popover::max_height`: 21 below the top of
  the screen. Past that the lower list shows what fits and scrolls one row at a time
  (the wheel, or the arrow keys past its first or last row shown).
- Known differences from the mockup:
  - the arrow's hover is sash-ui's (overlay 5% and a hairline, every corner 13) instead
    of on-accent 12% with only the right corners rounded;
  - the password field is sash-ui's compact field (white 8%, the focus ring) instead of
    black 22% with a 1.5 accent line, and the eye sits beside it rather than inside;
  - "Network settings" and "Bluetooth settings" open Settings at its first page (no
    request opens Settings at a page);
  - BlueZ gives speakers and headphones the same kind (audio), so the speaker glyph is
    not used: audio devices show earbuds in the lists and headphones once connected;
  - the font is sash-ui's (Manrope);
  - the mockup's glyph white 85% is drawn at the text level (92%).
- Mockup colours with no token: black 22% (the field), the on-accent at 12% (taken from
  the on-accent token's colour at 12% for Disconnect; not used for the arrow), white 30%
  (the dim arcs: drawn at 35% of the glyph), white 85% (glyphs), and the 1.5 accent
  focus line.
- Tests: 9 unit tests in popover/lists.rs (opening and going back, joining, Escape
  order, typing that survives a new state and prints nothing, join answers, connect and
  pair, switched off, keyboard walk and scroll, and an end-to-end run with stand-in
  backends on the system thread); a glyph test; the goldens quick-settings-wifi-{dark,
  light}-x1, quick-settings-bluetooth-{dark,light}-x1, quick-settings-wifi-password-
  dark-x1 and quick-settings-cover-dark-x1. The quick-settings sound and apps goldens
  were blessed again for the tile arrows.

## The shell not restarting after an update (owner, 2026-12-17), fixed

After `tools/install-sash.sh` the shell exited ("a new version was installed;
restarting") but sash-wm never restarted it. Cause: the shell starts the login's
autostart apps before it connects, while its privileged connection (WAYLAND_SOCKET,
passed by sash-wm without close-on-exec) is still inheritable; an autostarted app (an
Electron app) inherited it and kept it open, so sash-wm never saw the connection close.
That also handed the app a descriptor of the shell's privileged connection (unused).

- sash-ui's launcher (`new_session`) marks every descriptor above 2 close-on-exec
  (close_range with CLOSE_RANGE_CLOEXEC) in the child before exec: no launched or
  autostarted app inherits anything but stdin, stdout and stderr.
- sash-wm cuts a privileged program's connection when its process exits
  (`privileged_exited`, from the reaper thread every spawn already has), so a held
  descriptor can no longer keep a dead program's connection, or its privilege, alive;
  the usual `privileged_closed` path (and the shell's restart) follows.
- Tests: `apps::tests::a_launched_app_inherits_no_descriptor`,
  `tests::trust::a_privileged_program_that_exits_loses_its_connection_even_if_held`.

## File dialog C1 (owner, 2026-12-17), as built

docs/file-chooser-investigation.md with the owner's answers (option b: Files in a new
dialog role, the shell serving the portal). C1 is the plumbing and a minimal Open; the
portal is not yet in sash.portal or sash-portals.conf (C3), so no app reaches it yet.

- sash-wm: `Role::FileChooser` (trust.rs), first-party (the settings and blur) and
  nothing else privileged: no sash_shell_v1, layer-shell, window list, capture, lock, no
  sash_files_v1 or any app's relay; not one of Files' copies (`App::of_role` is None, so
  not counted toward its 16 and never sent paths). `sash_shell_v1` version 19:
  `start_file_chooser(fd socket, uint x11_parent)`, the shell only. file_chooser.rs:
  refused (the descriptor closed at once, so the shell's worker sees the end) when it is
  not a socket, while locked, with 8 dialogs running, or when /usr/bin/sash-files is not
  installed; else /usr/bin/sash-files `--file-chooser` starts through spawn_privileged
  with the clean environment, the socket inherited (CLOEXEC cleared on sash-wm's copy
  before the spawn, its number in `SASH_FILE_CHOOSER_FD`) and sash-wm's copy closed
  after it. sash-wm never reads or keeps it. The X11 parent (an X11 window id, 0 for
  none) is kept by the dialog's pid until its connection closes.
- Windows of the dialog role are always forced floating (windows.rs `classify`): with no
  parent they centre on the output's usable area in either default mode; with an
  xdg-foreign parent (zxdg_importer_v2) they centre over it; with an X11 parent the
  X11 window is their parent (and a modal one gets the redirection of xdg_wm_dialog_v1,
  xdg_hints.rs). Focus: no new rule. The shell's token (Origin::Shell) passes the typing
  guard; without one the dialog is a normal window. start_file_chooser does not exempt it
  (no `note_spawn`).
- sash-ui: `Ctl::create_dialog(WindowSpec, DialogSpec { parent, modal, token })` imports
  an xdg-foreign handle and sets it as the parent, asks xdg_wm_dialog_v1 for a modal
  dialog before the first commit, and activates the window with the token after its
  first buffer; `Ctl::start_file_chooser(OwnedFd, u32)` (shell, version 19). Through the
  wayland-protocols SCTK already re-exports: Cargo.lock unchanged.
- sash-shell: `org.freedesktop.impl.portal.FileChooser` (portal_chooser.rs) on the same
  object as Access and Screenshot, with the same Request and Close pattern and the
  same check that the caller owns org.freedesktop.portal.Desktop. OpenFile: options read
  with the investigation's caps (over one, or the whole request over 64 KiB: "other"
  at once, logged without content); the parent "wayland:<handle>" or "x11:<hex id>".
  SaveFile and SaveFiles answer "other" (C3). On the UI thread (shell/portal_ui.rs): a
  token is asked for only when a focused window's app id is the portal's app id (an
  empty app id never matches), waited for at most 1 s; then a socket pair, a worker
  writes the request and reads the answer (sash-files' wire format, chooser/wire.rs:
  length-prefixed, capped both ways), the answer is vetted (only local file:// URIs,
  one unless multiple, the filter and choices among those offered) and returned;
  the dialog ending without an answer is "other"; Close shuts the shell's end down,
  which ends the dialog. Locked, or sash-wm older than version 19: "other".
- sash-files: `sash-files --file-chooser` (chooser.rs): takes the socket from
  `SASH_FILE_CHOOSER_FD` (checked to be an open socket, then CLOEXEC), reads one request,
  and shows a minimal Open: the toolbar (parent folder, the path, `~` under home), the
  folder as a list (folders first, natural order, hidden files left out; folders only in
  folder mode), Cancel and the accept button (the app's label, else Open or Select).
  Keys Up, Down, Home, End, Enter, Backspace, Escape; double click. The answer is one
  file:// URI (C1 has no multiple selection, filters or choices), written once, then the
  dialog exits; the window closing is Cancel; the shell's end closing ends it. The
  dialog's app id is "sash-files". Save and SaveFiles: an error (the shell answers
  "other").
- Deviation from the investigation: C1's dialog is its own small view (ChooserApp), not
  a mode of FilesApp (the investigation's option i). A mode in FilesApp would have had
  to gate every operation (rename, Trash, the clipboard, drag and drop, tabs, drives,
  the state file, launching) for a minimal Open; the separate view has none of those
  paths. C2 decides between folding it into FilesApp (i) or sharing components (ii).
- Tests: sash-wm tests::file_chooser (6: the role's globals, exactly an ordinary client's plus the settings and blur, and a guessed bind; the real start path with this test binary standing in for Files (take_socket, the bytes both ways, the dialog role's connection); the
  socket handed on unread, the cap, not-a-socket, the X11 parent kept; floating centred
  without a parent; an imported parent and its export going; the real dialog parented
  and focused with a token after typing, unfocused without one, choosing a file by
  keys); sash-shell portal_chooser (9: no content in a printed request, the token only for the focused asking app, the parent strings, the caps, vetting answers,
  the result codes; a stand-in dialog on a private dbus-daemon, a crashed or lying
  dialog and a cap breach answering "other", Close mid-dialog); sash-files chooser/wire
  (round trips, every cap, only local file URIs, hostile bytes never panic, no content
  in Debug) and tests/chooser.rs (9, with goldens dark and light at scales 1, 1.5, 2).
- Known limits (C1): the folder is read on the UI thread; no sidebar, filters, choices,
  multiple selection or hidden-files toggle; the dock may group the dialog with Files
  (its app id); X11 parenting has no test with a real Xwayland window.

## Show in folder (owner, 2026-12-18), as built

Firefox's "Open containing folder" (and many apps, and the OpenURI portal's
OpenDirectory) call `org.freedesktop.FileManager1` on the session bus. Nothing in a Sash
session owned it, so the bus started Dolphin by activation
(/usr/share/dbus-1/services/org.kde.dolphin.FileManager1.service, `dolphin --daemon`)
whatever the folder default was.

- sash-shell serves `org.freedesktop.FileManager1` at /org/freedesktop/FileManager1
  (file_manager.rs) on its own connection and thread ("sash-filemanager"), only from
  main.rs and only when sash-wm runs the session (`SASH_OWN_SESSION=1`: nested, the bus
  is the host desktop's). The name is asked for with no flag: never replacing another
  owner and never replaceable; while another program holds it (a `dolphin --daemon`
  started by activation earlier) Sash waits in the bus's queue and gets the name when
  that program exits.
- ShowFolders opens each folder; ShowItems and ShowItemProperties open each item's
  folder with the item selected (Files' existing open path selects a path that is not a
  folder); an item that is a folder opens its parent with no selection (Files would
  enter it). Only `file://` URIs of local absolute paths (uri.rs's `from_uri`: no host
  but localhost, no `.` or `..`, no NUL), UTF-8 (sash_files_v1 and the Exec field codes
  take UTF-8), at most 4096 bytes; at most 64 URIs a call (the rest ignored, only their
  count printed to stderr), one window per folder and at most 8 folders a call, at most
  32 waiting for the UI thread. A call with nothing usable, or past the waiting cap, gets
  an error (InvalidArgs, LimitsExceeded).
- Where it goes: the default app for `inode/directory` by sash-ui's rules
  (recent_files::default_app over the mimeapps lists). Files (the default, or none):
  the path through sash-wm (`sash_files_v1`, the shell's existing `open_in_files`), so
  Files starts if needed and goes there; with an older compositor Files is brought
  forward. Another app: started with the folder (`apps::launch_with`), the app's
  startup id passed as XDG_ACTIVATION_TOKEN / DESKTOP_STARTUP_ID (at most 256 printable
  bytes, else dropped). sash_files_v1 takes no token: sash-wm brings Files forward
  itself. A built-in app other than Files is brought forward.
- Paths and startup ids are client text: no Debug output, never logged or recorded.
- Tests (sash-shell file_manager, 8, on a private dbus-daemon, never the session bus):
  calls arrive (folders, items, properties, the token); non-file, remote, relative,
  `..` and NUL URIs refused; the caps; the waiting cap; another owner keeps the name
  until it lets go, then Sash gets it; a folder item; the routing (Files the default,
  another default, no default) and a call on the bus routed by the folder default.
  The shell's own glue (`show_in_folder` in shell.rs) has no test of its own (no Ctl
  harness in sash-shell's tests).

## File dialog C2 (owner, 2026-12-18), as built

docs/file-chooser-investigation.md, step C2 ("Open in full"). FileChooser is still not
in sash.portal or sash-portals.conf (C3), so no app reaches the dialog yet.

- The dialog (sash-files chooser.rs) stays a view of its own (the investigation's
  option ii: Files' parts shared, not a mode of FilesApp): it uses Files' listing and
  reader (io.rs `list_folder` and `list_recent`, listing.rs `read_with` for the hidden
  files), its type icons (`app::type_icon`), its path field (app/path_bar.rs, its
  constants now public), the bookmarks reader (Favourites) and its sizes, dates and
  natural order. It has no rename, Trash, clipboard, drag and drop, tabs, details
  pane, state file or launching.
- Toolbar: back, forward, the parent folder; the path as crumbs, typed with a click or
  Ctrl+L (`~` and absolute paths; not there, not a folder or not a path gives a message
  in the footer); search (Ctrl+F, the shown folder's names, case-insensitive); "Show
  hidden files" (Ctrl+H, off each time the dialog opens); list and grid (not
  remembered). Alt+Left, Alt+Right and Alt+Up as in Files.
- Sidebar: Home; the favourites of the shared GTK bookmarks file (read only; a folder
  that is not there is left out); Recent only while a recent-files list is given and
  `privacy.recent_files` is not off (turning it off while open leaves Recent); "System"
  (the root) and the mounted drives from /proc/self/mounts (chooser/mounts.rs; 256 KiB
  cap, octal escapes undone, at most Files' drive count). Shown mount points
  (PROPOSAL): one level under /mnt and /media, under /media/<user>, and under
  /run/media/<user>. Nothing is mounted, ejected or asked of UDisks2.
- The folder is read on a worker thread ("chooser-io"; the newest request wins, the
  window is woken when it lands). `ChooserApp::new` still reads at once (tests);
  `run()` uses `unread` and the first read starts with the window.
- Selection: one item, or with the app's `multiple` Ctrl+click, Shift+click,
  Ctrl+Space and Ctrl+A. Folder mode (`directory`): folders only; the accept button
  takes the chosen folders, else the shown folder. Open with one folder chosen enters
  it. Enter opens the item under the keyboard, or answers when several are chosen;
  Backspace goes up; arrows, Home, End and the page keys move by position in the list
  and the grid (with nothing chosen End takes the last item, every other key the first).
- Filters (chooser/filter.rs): the app's filters as a picker ("File type"); globs
  (`*`, `?`, `[...]` with ranges and `!`/`^`, `\`; case-sensitive as GTK's) and MIME
  types (`type/*`, `*/*`) against Files' MIME guess; folders always show. A
  `current_filter` the app names is chosen first (offered alone when the app gives no
  list); the chosen one is answered as `current_filter`. A glob is matched without
  backtracking blow-up (a hostile pattern stays linear; a proptest checks it against a
  reference matcher).
- Choices: a checkbox for a boolean choice, else a picker of its options; answered as
  `choices`, vetted by the shell as before.
- Menus (the filter and the choices) are the Settings dropdown's menu drawn inside the
  window (the dialog has no popup surface of its own); Up and Down move in it, Escape or
  a press outside closes it, the rest of the window is inert meanwhile.
- C1's gaps closed:
  - A lock cancels every open dialog (shell/portal_ui.rs: the portal answers Cancelled
    and the socket is shut down, so the dialog exits).
  - sash-wm refuses `start_file_chooser` while locked (tested:
    `no_dialog_starts_while_locked`, nothing started, the socket ends).
  - The folder is read off the UI thread (above).
  - The shell forgets a finished dialog at once (the worker wakes the UI thread after
    answering, and the records of answered requests are dropped there).
  - X11 parents: not tightened, reported instead. sash-wm cannot check that an X11
    window belongs to the asking app: `start_file_chooser` comes from the shell and
    names no client, every X11 window shares Xwayland's one connection, and an X11
    window's pid is not trusted (owner, 2026-12-16). Proposal for the owner: accept
    `x11_parent` only when that X11 window has the keyboard (or was the last focused
    window) when the request arrives, else open the dialog without a parent, centred.
    Today an unmanaged or unknown XID is already ignored.
- Deviations: no thumbnails in the grid (type icons only); no sort header (Files' order:
  folders first, natural order); no "Missing" rows for favourites; the dialog's view
  modes are not remembered. Design values are in docs/design.md ("FILE DIALOG", C2),
  new ones marked PROPOSAL.
- Tests: sash-files tests/chooser.rs (21: the C1 tests plus hidden files, filters as a
  picker and echoed, several files only when allowed, several folders in folder mode,
  choices, a typed path, search, the sidebar, the grid and its keys, a folder of 5000
  files, an unread dialog reading nothing before it starts; goldens dark and light at
  scales 1, 1.5 and 2 of the list, and of the full dialog with choices, the grid and
  the open filter menu at scale 1; fixtures have fixed times, made-up names and no
  icon theme, so the goldens show the fallback type icon); chooser/filter.rs (4 tests
  and 3 proptests); chooser/mounts.rs (2); sash-shell portal_chooser
  `a_lock_cancels_an_open_dialog`; sash-wm tests::file_chooser
  `no_dialog_starts_while_locked`, and the real-dialog test now waits for the folder
  read. A socket test reads with a 10 s timeout (it hung once when no answer came).

## File dialog C3 (owner, 2026-12-18), as built

docs/file-chooser-investigation.md, step C3 ("Save and SaveFiles, then switch on"), all
as recommended. FileChooser is now in sash.portal and sash-portals.conf
(`org.freedesktop.impl.portal.FileChooser=sash;gtk`); tools/install-sash.sh already
installs both files on every run (its comment now names FileChooser).

- sash-shell (portal_chooser.rs): SaveFile and SaveFiles served like OpenFile (the
  caller must own org.freedesktop.portal.Desktop; the same caps; "other" over a cap).
  Options are read per call: Save and SaveFiles ignore `multiple` and `directory`;
  `current_name` and `current_file` only for Save; `files` only for SaveFiles, each name
  checked like a typed one (not empty, not "." or "..", no "/" or NUL, at most 255
  bytes; the portal's trailing NUL taken off) and the whole call refused ("other") when
  one fails or there are none (a dropped name would shift the answer's order); SaveFiles
  takes no filters (the spec has none). The answer is vetted per call: Save exactly one
  URI; SaveFiles one per name, all in one folder, no two the same; file:// only as
  before. `writable` is never sent. Unchanged: the token rule, Close, the lock.
- The dialog (sash-files chooser.rs, chooser/save.rs):
  - Save: the footer's name field ("Name", 233 wide, PROPOSAL) holds `current_name`, or
    the name of `current_file`, whose folder the dialog then starts in (current_file
    wins when its folder is there; else current_folder when it is an absolute existing
    folder, else home). The name without its extension is selected (a new opt-in
    selection in sash-ui's text field, below); typing replaces only it. A file clicked
    puts its name there (its stem selected); a double click or Enter on it saves to it.
    Save (or Enter in the field) checks the name: a reason in the footer for an empty
    name, "." or "..", "/", NUL, over 255 bytes, or an existing folder's name (refused,
    not entered); an existing file (or anything else that is not a folder, a link
    included; a link to a folder counts as a folder) asks "Replace <name>?" (Replace in
    the danger tone, Cancel; the keyboard starts on Cancel; Escape is Cancel), the only
    question. A path typed in the path field (Ctrl+L) to a file, there or not, in an
    existing folder fills both: the folder is entered and the last part is the name. Else the answer is the one
    URI. The dialog never makes, opens or writes the file. Recent is not offered in
    Save or SaveFiles (no folder to save into).
  - SaveFiles: folders only; "N files to save" in the footer; Save answers the chosen
    folder (one folder clicked) else the shown one, with every name in order; a name
    taken in the folder (anything there, a broken link too) or earlier in the call
    becomes "stem (2).ext", "(3)" and so on up to 9999 (save.rs `unique_names`; the
    number before the last dot; the stem shortened to keep 255 bytes, never cutting a
    UTF-8 character). No question is asked. When the answer would not fit the socket's
    64 KiB message (many names in a long path), the footer says so and nothing is
    answered (the user can Cancel); when no free name is found, likewise.
  - New folder (Save, SaveFiles and Open's folder mode; not plain Open): a toolbar
    button; a row at the top of the folder with a free name selected ("New folder",
    else Files' "New folder 2"); Enter makes it with the name checked as above (a failure
    gives Files' reason in the footer, e.g. "That name is already taken", and the row
    stays); then Save and SaveFiles go into it, folder mode chooses it. Escape takes the
    row away. It is the only thing the dialog makes on disk.
  - Keys: Enter in the name field saves; Ctrl+A, Backspace and the arrows stay in the
    fields (name and new folder); Escape closes the question or the row first, then the
    dialog.
- sash-ui: a text field may have its first part selected (`Ui::select_field_prefix`;
  `FieldEdit` with `field_edit` and `set_field_edit` to carry it over an app's
  rebuild): drawn as the whole-text selection is, typing replaces the part and goes on
  at that point (a caret inside the text, only ever set this way), Backspace removes
  before it, an arrow, Home or End ends the selection (caret at the end, as before);
  any other change of the text puts the caret at the end. Fields that never ask for it
  are unchanged (every existing golden unchanged).
- sash-wm, the X11 parent (owner, 2026-12-18): `start_file_chooser`'s `x11_parent` is
  kept only when that X11 window (by its id or the frame it is mapped in) is the focused
  toplevel when the request arrives: the window with the keyboard, or, while the
  keyboard is on no window (a layer surface such as the launcher), the layout's focused
  window. Otherwise the dialog gets no parent and opens centred. Decided before the
  test-only fake start too. docs/trust.md says so.
- Deviations: an existing folder's name typed in Save is refused with a reason, not
  entered (the investigation left it open); choosing a file with the keyboard does not
  fill the name (only a click, a double click or Enter on it); the filter does not
  change the typed name's extension; SaveFiles shows the count, not the names.
- Tests: sash-files chooser/save.rs (4 and a proptest of unique names: in order, valid,
  distinct, free, a free name kept); tests/chooser.rs (10 more, 31 in all: the name and
  its stem selection across a re-read, current_file, one URI and nothing made, the
  reasons, the Replace question by pointer, keys and Escape, New folder in Save and
  folder mode, SaveFiles' unique names, a chosen folder and an answer too large, a typed
  path filling folder and name, links to folders and broken links, the answer over a
  socket; goldens of Save and of the Replace question, dark and light at scale 1);
  sash-ui tests/widgets.rs `a_field_with_its_first_part_selected`; sash-shell
  portal_chooser (4 more: options per call and hostile SaveFiles names, answers vetted
  per call, SaveFile and SaveFiles over a p2p bus with a stand-in dialog, a wrong count
  and a "/" name answering "other", and on a private dbus-daemon a stranger's SaveFile
  and SaveFiles refused while the frontend's SaveFiles is answered); sash-wm `file_chooser::tests` (the decision) and
  tests::file_chooser `an_x11_parent_is_kept_only_while_it_is_focused` (a real Xwayland
  with two X11 windows and a Wayland one; skipped, and said so, without Xwayland); the
  C1 test that expected an unknown XID to be kept now expects none. Every socket read in
  the new tests has a timeout.
- Known limits: right-to-left names in the field (no bidi, as every field); the caret
  inside a name cannot be moved by keys (the fields have no caret movement); a real GTK
  app through the real portal is not tested (the VM, when VM tests resume).

## Text Editor uses Sash's bar (owner, 2026-12-18)

- The owner asked for the Text Editor to use the same window bar as the other apps.
  sash-text-editor now asks for server-side decorations (`own_bar: false`, option A as
  Files, Software, Gallery, System monitor, Calculator and Settings): sash-wm draws the
  34 px bar (close and maximize on the left, the title) while it floats or is maximized,
  and the outline only while it is tiled, as for every other app. The title is the shown
  tab's name with " – Text Editor" (client text, never logged).
- Removed from the editor: its own close, maximize and minimize buttons (Target::Close,
  Maximize and Minimize, `ctl.set_maximized` and `ctl.minimize_window` from them), the
  press on the empty row that moved the window (`ctl.move_window`), and the 55 px kept
  empty for that. The tabs, "+", Find, the sidebar and the menu stay in one row under
  the bar, now 47 high with padding 0 13 like Files' tab row (PROPOSAL, docs/design.md).
  Closing a window stays on the bar's close, Ctrl+Shift+W and the menu; minimize has no
  button (as for every app with Sash's bar; the keybind still minimizes).
- sash-wm unchanged: integrated decorations (a first-party app asking client-side) stay
  for a later app that asks; no app does now.
- Tests: the editor's goldens re-blessed (looked at: no window buttons, the row 47
  high); `without_its_own_top_row_the_buttons_go` and its golden removed (the normal
  case now); the tab-row pointer positions in `many_tabs_scroll_like_a_browser` moved;
  sash-wm `the_real_editor_has_sashs_bar_and_opens_what_the_shell_sends` (the real
  editor is not integrated: the outline while tiled, the full bar while floating).

## Tiling apps with a large minimum (owner, 2026-12-18), fixed

- Reported: the Text Editor, Gallery and the System monitor did nothing on mod+F or on
  quick settings' Layout switch to Tiled; other apps tiled.
- Cause: not the apps. The owner's default mode is floating, so each new window gets a
  placeholder leaf next to the focused window (`BspTree::insert_with_mode`). A floating
  target has no tile, so the orientation is taken from the whole usable area, which is
  wide: every placeholder splits the newest side by side and the leaves halve, 2560,
  1280, 640, 320 on 5120 x 1440. mod+F on a window that was not moved, and tile-all,
  return a window to its leaf (`try_tile`), which refuses when the leaf is under the
  client's minimum (Files, Software, Gallery and the System monitor 720 x 480 plus the
  bar, 722 x 516 outer; the Text Editor 640 x 400): a 640 leaf is under it, so nothing
  happened, silently. It depends on the order windows were opened in, not on the app:
  why it was those three on the owner's machine is not confirmed (likely they were
  opened after the others; opening Files last would show it). Reproduced headless with
  the real binaries (default floating, 5120 x 1440, five apps one after another, then
  tile-all): the 4th and 5th stayed floating in either order (Files and Software when
  the order was reversed). Apps with a small minimum (a terminal) fit a 640 or 320 leaf,
  which may be why others seemed to tile.
- Fix (sash-wm layout, `MonitorLayout::tile_elsewhere`): a window whose leaf cannot
  hold it is tiled by the drop rules instead: at its floating rectangle's centre (the
  M19b cell, zone, 50:50, the minimum with the other axis), else by splitting the
  largest tile at its centre; if it fits nowhere nothing changes, as before.
  - mod+F: after its leaf (and after a moved window's drop at its centre), for any
    window.
  - Tile-all: every window goes back to its leaf first (lossless where it fits); then
    only windows whose own minimum is above the minimum tile (233 x 144) and whose leaf
    cannot hold them are placed by the drop rules. A window with no such minimum keeps
    the M19b rule (it stays floating; the existing lossless proptest and unit test are
    unchanged and pass).
  - `try_tile` itself is unchanged (forced-floating changes and the shrink rule's return
    use it).
- Deviation from "Moving tiles": "a window not moved still returns to its leaf" and
  "tile-all restores the tree" now hold only where the leaf can hold the window; where
  it cannot (an app's minimum for tile-all; any reason for mod+F), the window is placed
  by the drop rules rather than left floating.
- Tests: `layout::monitor::tests::tile_all_tiles_apps_whose_leaf_is_under_their_minimum`
  (with a control: minimum 0 tiled before the fix) and
  `toggle_tiles_an_app_whose_leaf_is_under_its_minimum` (and floating and tiling the
  last one again keeps the tree); both failed before the fix (window 4 stayed
  floating).
- Found on the way (pre-existing, not fixed): proptest
  `float_all_then_tile_all_is_lossless` fails at HEAD 5e41040 too for the input area
  233 x 575 with a fixed-size 1 x 1 window, a top panel and the area then set to 1 x 361
  and 1 x 1: a floating window ends at a 1 x 0 rectangle and breaks the visibility
  rule. Its seed (`cc 7e4e06ce60cb6eb122f54f4b47318b94d013c09f3ac3568065ea79f6072959c7`)
  was not added to proptest-regressions (it would fail the suite); it
  is for the owner.
- Not changed (for the owner): placeholders opened while the default mode is floating
  still split side by side from the whole area, so the tree tile-all restores is a
  chain; choosing the orientation from the focused window's floating rectangle, or
  placing the placeholder by the M19b rules, would give a better tree.

## Dock app menu to mockup 52 (owner, 2026-12-18)

The dock's right-click menu on an app is rebuilt to mockup 52 ("Dock right-click menu on
an app, version 2 with window previews"); values in docs/design.md, "DOCK".
Only the dock's app and window menus changed; the tray, desktop, sharing and launcher
menus keep their look.

- sash-shell (menu.rs): the dock menus sit on the power menu's panel, 233 wide, rows
  with a 17 glyph slot. New window (or Open), the app's own Desktop Actions (sash-ui
  `apps::launch_action`, through an activation token like a launch; at most 8), then from
  two windows up "Windows" with a row per window (at most 4, newest first): a preview
  slot 89 x 55, the title wrapped on two lines of 17, a status line (In front,
  Minimized, Workspace N), a close chip on the row under the pointer or with the
  keyboard's focus; then Show all windows (Show all N windows past 4). Then Pin or
  Unpin, Add to desktop, Move left and right (up and down), Move to workspace N for a
  single window, Close window or Close all windows. Delete on a window row closes that
  window. A minimized window's own tile: the app's rows, Restore, then (kept from the
  earlier menu, not in the mockup) the pin, Add to desktop and workspace rows, Close
  window.
- The pictures: after the menu's popup is configured the shell sends
  `set_menu_preview(popup, window, slot)` for each window row (sash_shell_v1 version
  20). sash-wm (menu_previews.rs) draws the window's live picture through the window
  switcher's `window_into`, fitted into the slot keeping its shape, rounded 5, under the
  popup, and answers `menu_preview_placed` with where. The shell then leaves exactly
  that rectangle clear (its corners keep the backdrop, a minimized window's keeps half
  of it, so its picture shows at 50%); the close chip is drawn by the shell on top.
  Closing the menu sends `clear_menu_previews`. At most 4; nothing while locked;
  forgotten on lock, on the window closing, the surface going and the shell's object
  being destroyed.
- Show all windows: `show_app_windows(window)` opens the window switcher at once with
  only that window's app's windows (the same app id), most recent first, the shown
  workspace's then the others' (choosing one elsewhere shows its workspace), and it stays (no Alt to let go):
  Tab, the arrows and Q as usual, Up and Down too, Enter or a click chooses, Esc or a
  press outside ends it.
- Tests: sash-theme `the_dock_menu_colours_are_the_design`; sash-shell unit (the
  mockup's order with three, one and no windows, at most four then Show all N, the
  app's own actions and "new-window", a minimized window's menu, workspaces, the 233
  width and the clear picture, the keyboard with Delete, the chip under the pointer);
  goldens `dock-menu-{one,several,none}-{dark,light}-x1` (replacing `menu-dark-x1`
  and `menu-light-x1`; they show the clear rectangles, not pictures, which only
  sash-wm draws); sash-wm `tests::menu_previews` (kept, fitted, capped at 4, removed,
  forgotten on close and lock, another client's surface ignored; the sticky switcher
  of one app's windows, also from another workspace), the GPU test
  `gpu_menu_preview_draws_the_window_where_it_said` (ignored without a GPU; run on the
  development machine: the picture is drawn in the answered rectangle, nothing beside
  it, gone after clear) and the real-shell test
  `the_dock_menu_pins_moves_and_handles_several_windows` (the new order, both pictures
  placed and cleared, rows chosen by keyboard, Show all windows opening the sticky
  switcher, Delete closing only that window).
- Force quit was built on 2026-12-22 ("The session log and Force quit"). Not built then (for the owner): Force quit and "Not responding" turning Close into Force
  quit (sash-wm would kill a client: a new privileged capability, a trust question);
  the long press; the 120 ms fade and 8 px rise on opening; SingleMainWindow (not parsed
  from desktop files yet); a pin glyph (none in the chrome set). The menu is one
  keyboard group like the power menu: Up and Down move, Tab does not; the close chip of
  the focused row is a stop of its own. The status says "Minimized" (Sash's spelling;
  the mockup has "Minimised"). The shell groups windows by desktop entry, sash-wm's Show
  all by the exact app id: an app whose windows carry different app ids may list fewer
  there. The menu closes after
  a window's close chip or Delete instead of dropping the row. A picture keeps the
  shape it had when the menu opened if the window is resized while it is open.

## Wallpapers you pick (owner, 2026-12-18), as built

The owner: in Settings, wallpapers are chosen by hand, not everything found in Pictures
and Downloads ("Pick, then keep"). Settings' Appearance page no longer has the gallery.

- "Add pictures" (the wallpaper section's button, where "Choose a picture" was) opens
  Sash's file dialog through the portal: org.freedesktop.portal.FileChooser.OpenFile on
  org.freedesktop.portal.Desktop, session bus, parent_window "", title "Add wallpapers",
  `multiple` on, `accept_label` "Add", one filter "Pictures" (image/png, image/jpeg,
  image/svg+xml and the globs `*.[pP][nN][gG]`, `*.[jJ][pP][gG]`, `*.[jJ][pP][eE][gG]`,
  `*.[sS][vV][gG]`: the dialog's globs are case-sensitive, the loader is not).
  sash-settings/src/pick.rs, on a thread of its own with its own connection (wake 6).
- The Request pattern: the Response match rule on the path the `handle_token` predicts
  is added before the call (a different returned handle is matched too); a Response
  counts only from the connection that answered OpenFile; a NameOwnerChanged for that
  connection (or it being gone already) ends the wait as a failure, so Add is never
  stuck. A second Add while a dialog is open says "Choose pictures in the file dialog."
- The answer is distrusted: only local `file://` URIs (no host or localhost), escapes
  decoded, UTF-8, absolute, no `..`, no control characters, at most 4096 bytes, .png,
  .jpg, .jpeg or .svg in any case (sash-wm's `wallpaper` rule); at most 1024 URIs read;
  each once. Other files are left out and the page says so.
- Kept: `$XDG_STATE_HOME/sash/wallpapers` (else ~/.local/state/sash/), one path a line,
  newest pick first, at most 34 (the rest of a pick is not added and the page says how
  many; nothing kept is dropped), the folder 0700, the file 0600, written through a
  temporary file, fsync and a rename; read with a size cap, bad lines skipped. A kept
  picture whose file is missing is hidden, not forgotten (a drive may be away); files
  are checked when the page opens and when the list changes, not on every build.
- The row (docs/design.md, "Wallpapers you pick"): the default, the wallpaper in use
  when it is none of the others (a user file chosen before, or a picture removed while
  in use: no Remove), the picks, then at most 10 of the system's (/usr/share/backgrounds,
  /usr/share/wallpapers). Clicking a picture sets `wallpaper`. Remove (a button under
  each pick, named "Remove <name>") takes it out at once with Undo; the keyboard goes to
  Undo, and after Undo to the picture.
- No bus, no portal, a portal that fails or goes away: the page says why under the title
  (pick::Unavailable::reason). Paths are the user's data: never logged or recorded.
- zbus is now a direct dependency of sash-settings (=5.19.0, the features sash-shell
  uses; no new crate in Cargo.lock: one line for the dependency edge), as sash-files has
  it, instead of putting the client in sash-shell's library.
- Not changed: the Lock screen page's "Choose a picture" gallery still shows the pictures
  scanned in ~/Pictures and ~/Downloads (and the system's); the scan stays for it.
- Your profile picture too (owner, 2027-01-01): Users' Change picture opens the same file
  dialog at once, in place of its page of found pictures: title "Choose a profile picture",
  one file, "Choose", PNG and JPEG only. The picture chosen is set at once, shrunk to 256 px
  as before. One dialog at a time for both pages; the page says why when none can open.
- Tests: pick.rs unit tests (URIs, the filter, the list 0600 with the cap and Undo, a
  missing file); tests/portal.rs on a private dbus-daemon with a stand-in portal
  (pictures picked with the options checked, cancelled, "other", a forged Response from
  another connection ignored, no portal, no bus, a portal that goes away); look.rs
  `wallpapers_you_pick`, `adding_pictures_says_why_not`, `the_wallpaper_row_with_picks`
  (goldens settings-appearance-picks-dark-x1 and -light-x1, looked at); the Appearance
  goldens re-blessed. Removed: the four gallery tests and the goldens
  settings-gallery-dark-x1 and settings-appearance-picture-dark-x1.

## Panels drawn blank on first show (owner, 2026-12-18), fixed

- Seen on the owner's session: the first Alt+Tab, Super+Tab or volume change showed only
  the glass; the content came with the next Tab or key. Two causes, both reproduced in
  the headless harness with the real shell before the fix.
- The switchers: the shell reports where sash-wm draws the windows
  (`set_switcher_previews`, `set_workspace_previews`) when its panel is configured,
  before the panel's first buffer. sash-wm took them only from a mapped surface
  (`layer_roots`), so the one report of a first show was dropped and nothing drew the
  windows until the selection moved and the shell sent them again. (The harness tests
  missed it: `switcher_reveal_now` and the real 120 ms timer both revealed, and the
  second reveal sent the previews again.) Now any of the shell's own layer surfaces is
  accepted, mapped or not; a surface with no layer role is still refused, and nothing is
  drawn before the surface is (as `set_icon_rect` already did). `set_menu_preview` takes
  the same check (`Sash::is_layer_or_its_popup`); the dock menu is a popup of the dock,
  which the old check already took before its buffer, so the menu's blank previews are
  not explained by this.
- The volume and brightness indicator (the display number of Identify, the banners and
  the screenshot notes use the same clock): the shell kept a clock of its own
  (`Shell.epoch`), made when the shell was built, before main.rs set up its buses and
  connected; the runtime's frames
  carry `now` on the runtime's clock, made later. The indicator's fade started in the
  shell's future, so its first frames advanced nothing (sash-ui's `Ui::advance` ignores a
  time before its own), drew nothing, asked for no frame callback, and the animation
  stopped at its first, transparent frame over the glass; a second key showed it at once.
  `Shell::start` now takes the runtime's clock (`Ctl::epoch`, new). Idle is still 0
  frames: nothing redraws by itself.
- Tests: shell_app `the_volume_indicator_comes_in_by_itself_on_its_first_show`,
  `the_window_switcher_is_drawn_on_its_first_show` and
  `the_workspace_switcher_is_drawn_on_its_first_show` (the real shell built 300 ms before
  it connects, as main.rs does; the switchers revealed by their own timer only; the
  shell's loop may not sleep out a whole nap before the panel is drawn and the previews
  kept), switcher `previews_before_the_panels_first_buffer_are_kept`, menu_previews
  `a_preview_before_the_surfaces_first_buffer_is_kept`, GPU
  `gpu_switcher_previews_before_the_panels_first_buffer` (frames into one kept target with
  one damage tracker, as on DRM). Each failed before its fix (the menu test's layer
  surface part; its popup part passes either way). Identify, the banners and the
  screenshot notes are covered by the same clock change, not by a test of their own; all
  of it is shown in the harness, not yet on DRM.

## Tiling like Hyprland (owner, 2026-12-19): investigation

The owner asked for tiling that behaves like Hyprland's dwindle (and bspwm), also for keyboard
moves, because Sash's tiling felt weird and unpredictable. docs/tiling-investigation.md
compares Hyprland v0.57.2's source (and its example config, which sets
`preserve_split = true`), bspwm and Sash at 03d7d97. Nothing is built; the owner is asked.

- Main causes found:
  1. A new window splits the tile under a resting pointer, not the focused one, and Sash
     never warps the pointer.
  2. The diagonals of that tile choose the axis, so wide tiles stack into ribbons on
     repeated launches.
  3. Launches from the dock and from a keybind place differently.
  4. The 233 x 144 minimum (with client minimums) at insertion switches axis or floats new
     windows.
  5. The shrink rule floats and returns tiles by itself.
  6. mod+Shift+arrows' global least-centre-movement search.
  7. mod+F back to tiling has three outcomes.
  8. The resize keys do nothing on a right or bottom column.
  9. Directional focus includes floating windows.
- Proposed rules R1 to R7:
  - R1: split the focused tile, the axis by its aspect, the side by the pointer's half
    (only while the pointer is over that tile, else second), 50:50; placeholders never
    count.
  - R2: no minimum at insertion and no shrink rule; the minimum stays for dividers.
  - R3: Hyprland's movewindow (the swap rule with a single sibling, else into the tile
    1 px past the cell edge, split by R1).
  - R4: directional focus among tiles only; wrap at the edge per the owner.
  - R5: drops through R1; snap zones, Shift and the home rule are kept.
  - R6: mod+F returns to the leaf unless the window was moved (then R1 at its centre).
  - R7: resize from the opposite edge at a boundary, the quadrant corner, and inner
    compensation.
- Kept: two modes, one Layout trait, the BSP tree with fixed split axes, gaps 13/8,
  placeholders and lossless float-all/tile-all, no warps, no new settings.
- Owner questions Q0 to Q12 are in the investigation, each with a recommendation:
  - the owner's Hyprland version and binds;
  - movewindow or swapwindow;
  - wrap at the edge;
  - togglesplit on mod+J (R3 can no longer stack two side-by-side windows by keyboard);
  - triangles for drops;
  - the minimum tile;
  - the pointer deciding the side only over the target tile, since Sash never warps.
- Steps T1 to T5, about three to four days of work; T1 and T2 remove causes 1 to 6.

## Tiling like Hyprland (owner, 2026-12-19), as built

The owner accepted docs/tiling-investigation.md as recommended (R1 to R7, Q1 to Q12),
with focus wrapping at the screen's edge (Q2) and togglesplit on mod+J (Q6). The
owner's Hyprland is the default config (dwindle, `preserve_split = true`). Built in
sash-wm only, steps T1 to T5. Unchanged: two modes, one Layout trait, the BSP tree with
fixed split axes, gaps 13/8, placeholders, lossless float-all/tile-all, forced floating,
snap zones, Shift at release floats, the token focus rule (G1), no pointer warps, no new
settings.

- R1, new windows (`MonitorLayout::place_tiled`, `insert_tile`): the focused window's
  tile is split (else the tile under the pointer, the nearest cell when the pointer is
  in a gap, else the most recently focused tile). The axis is the tile's aspect (w >= h
  side by side). The new window is first only when the pointer is inside that tile's
  cell, in its left or top half; otherwise second. 50:50. A pointer that never moved
  is no pointer. Placeholders never count (the focused tile must be tiled).
- R2, no minimum at insertion: a new window never switches axis and never floats for
  room; the shrink rule (newest tiles floating when the usable area shrinks, coming
  back later) is removed with `floated_for_size`, `size_floats`, `fit_tiles_to_area`,
  `touch`, `try_tile` and `tile_elsewhere`. The 233 x 144 minimum (or the client's
  minimum) still stops dividers the user moves. A tile from a degenerate area floats
  at least 1 x 1.
- R3, mod+Shift+arrows (`move_focused_tile`, Hyprland's movewindow): if the split the
  window shows next to (`BspTree::shown_parent`, placeholders skipped) divides across
  the move and its other side is one tile, the two swap (`swap_children`, ratio kept).
  Otherwise the point 1 px past the middle of the cell's edge that way: outside the
  usable area nothing happens (Q4); else the window leaves its leaf and splits the tile
  then under that point by R1, the point standing in for the pointer. Never refused
  for size, never floats; focus stays. The hand-traced cases A to E hold (unit test).
- R4, mod+arrows from a tile (`neighbour`, `geometry::tile_in_direction`): tiles only;
  the tile touching that edge and sharing length, the most recently focused, then the
  topmost (left/right) or leftmost (up/down). At the usable area's edge focus wraps to
  the tiles on the far edge that share length; a tile spanning the whole axis goes
  nowhere. Floating windows keep the geometric pick (mod+arrows snap them anyway).
- R5, dropping a dragged tile (`plan_drop`): the release tiles it by R1 at the pointer
  (the cell under it, its aspect, its half); always, never "no room". Kept: snap zones
  win, Shift floats, mod+F during the drag switches, a release in its own former
  rectangle restores its leaf, the preview is the result.
- R6, mod+F back to tiling (`toggle`): not moved since it floated and its leaf holds it
  (its client's minimum): back to its leaf. Moved, or the leaf cannot hold
  it: tiled at its centre by R1 (the cell under it, else the nearest). "Cannot hold"
  means its client's own minimum: a leaf only under 233 x 144 is used, so mod+F twice on
  a small tile restores the identical tree (a choice for the owner: the investigation's
  wording also allowed the minimum tile). Tile-all is
  always lossless (every window back to its leaf, whatever its minimum).
- R7, resizing tiles: keyboard (meaning kept: L wider, H narrower, J taller, K shorter)
  moves the right or bottom divider, else the left or top one the other way; nothing
  only when both edges of an axis are on the boundary. mod+right-drag on a tile uses
  the press's quadrant (`geometry::quadrant_corner`; floating windows keep the 3 x 3
  grid); a boundary edge pulls the opposite divider, which follows the pointer. The
  window's other divider on that axis, when it lies inside the pulled split, is held at
  its absolute position (`Pull`, `move_split_holding`), so only the window and its
  neighbour change (smart resizing). Dividers stop at the minimum tile.
- togglesplit, mod+J (`Action::ToggleSplit`, `toggle_split`, `BspTree::flip_split`):
  the focused tile's shown split turns the other way, children and ratio kept. Clash
  check: mod+J was free (mod+Ctrl+J moves, mod+Ctrl+Shift+J resizes; the old
  mod+H/J/K/L focus rows are gone); a keybind test covers it.
- Replays: new bundles record `"placement": "dwindle"`. Bundles recorded with "m19b" or
  "m19c" replay with the M19b placement in test builds (`Legacy::M19b`: zones, the
  minimum with the other axis, else floating); bundles with no field use rule A. Only
  the placement is kept: the shrink rule, the old mod+Shift+arrows search, focus without
  wrap and the 3 x 3 grid on tiles are not replayed (known limit); every fixture in the
  repository still replays to its recorded layouts.
- The proptest seed `cc 7e4e06ce…` of `float_all_then_tile_all_is_lossless` (the shrink
  rule floating a degenerate tile) is moot with R2; it is kept in the regression file
  and passes. The property now asserts the identical tree.
- Known differences from Hyprland: no pointer warps (superseded for mod+arrows, owner
  2026-12-20: the pointer follows focus moves, M19a) (the pointer picks the half only
  inside the target), no pseudo, no preselect, no per-config options, smart resizing
  holds one inner divider (as Hyprland), nothing past the screen edge to another
  monitor (one display).

## Layout switch sets the default; dragged tiles stay tiled (owner, 2026-12-19)

Two requests from the owner, both decided by the owner. Built in sash-wm, with small
changes in sash-shell (the switch) and sash-settings (one line of text). No new setting,
no new protocol request or version, no new crate.

### Quick settings' Layout switch sets the default mode

- `sash_shell_v1.set_layout` (unchanged on the wire) floats all or tiles all on the shown
  workspace as before, and now also sets `default_mode`, the existing per-monitor
  default mode on the closed list, through `Sash::set_default_mode_setting`
  (settings.rs): the same steps as Settings' `set` (value, `apply_setting`, the 0600
  state file, `broadcast_settings`). Settings' "New windows open" picker changes at once;
  new windows open in that mode. The shell's settings permissions are unchanged
  (`SHELL_KEYS` stays appearance and Do not disturb): the change goes through the shell's
  own request, which only the shell may send. This was the smaller choice: no new key
  the shell may set, no second round trip, and the switch and the setting can never
  disagree.
- `sash_shell_v1.layout` is now the default mode (sent at the bind and on every change,
  also when Settings changes it: `apply_setting("default_mode")` refreshes the shell).
  Before, it was what the windows were in (`MonitorLayout::arrangement`, and the
  remembered `chosen_layout` with no window), both removed. Float all or tile all by
  keybind change no default and so not the switch.
- The switch is per monitor like the default mode, so it is the same on every workspace;
  set_layout still floats or tiles only the shown workspace's windows.
- A click on the segment already shown sends set_layout again (popover.rs): after float
  all by its keybind, Tiled tiles everything again. Before, it sent nothing.
- The debug toggle (mod+Ctrl+D) goes through the same function, so Settings and the
  switch follow it.
- Settings' detail line under "New windows open" reads "The Layout switch in quick
  settings sets this too".
- The XML descriptions of set_layout and layout say the new meaning. The header's "events
  never change meaning" is bent (description only, same version): the shell and sash-wm
  ship together; an older shell on this sash-wm shows the default mode, a newer shell on
  an older sash-wm gets the old behaviour. For the owner.

### A dragged tile stays tiled

Every move of a tile goes through one path: `begin_drag` (the tile floats for the drag
at its visible rectangle, `Drag::retile` set) -> `drag_motion` -> `end_drag` (the
release, a lost or replaced grab, the session lock) -> `MonitorLayout::plan_drop`. The
paths found and what each does now:

| How the drag ended or what was under the pointer | Before | Now |
|---|---|---|
| Over another tile's cell (a gap counts as the tile it borders) | insertion rule | insertion rule (unchanged) |
| Inside its own former visible rectangle, or no motion at all | its own leaf | its own leaf (unchanged) |
| Over a floating window | the tile beneath | the tile beneath (unchanged) |
| A snap zone (8 px edges, 55 px corners, the top's maximize) | floated and snapped | no zone for a tile: dropped by the rows above/below |
| Shift held at the release | floated where let go | ignored for a tile |
| Outside the usable area (over the dock or a panel, past an edge) | the nearest cell | its own leaf |
| Over a layer surface above the windows (pointer None) | the focused tile | its own leaf |
| mod+left drag, the bar of a maximized tile, the app's xdg move, an X11 move | all the same path | all the same path |
| The grab lost (another grab, the session lock) | the release rule | the release rule (tiled) |
| The window closed mid-drag | gone | gone (unchanged) |
| mod+F during the drag | floats at release | floats at release (unchanged; no zone even at an edge) |

- The own leaf always exists: a floating window keeps its leaf as a placeholder, so
  "back to its leaf" is the tree from before the drag (tested with `outline`).
- `Drag::keeps_tile` decides: a move that started on a tile. Snap zones are not computed
  for it (`drag_motion`), Shift is not read at the release (`end_drag`) or in the
  preview (`drag_preview`). The preview comes from `plan_drop`, so it shows where the
  tile will go (its old place when nothing is under the pointer); none only after mod+F
  chose floating. It is worked out again on every motion and on every `arrange` during
  a drag, so a window opening or closing under a still pointer moves it too.
- While a tile is dragged, actions that would change it meanwhile are ignored: the
  keyboard move and resize, mod+arrows (snap), the quarter chords, minimize,
  mod+Shift+arrows, mod+J, float all and tile all; an app's maximize or fullscreen
  request gets its reply and nothing else. mod+F still switches tile or float at release.
  Workspace keys already did nothing during a drag.
- Floating windows' drags are unchanged: snap zones, their preview and the snap at
  release.
- Replays: new bundles record `"drop_rule": "sticky"`; bundles without it replay with
  the older drop (`MonitorLayout::old_drops`, tests only: zones and Shift float a tile,
  the nearest or focused tile from anywhere). The one fixture still replays.

### Tests

- New: `placement::snap_zones_and_shift_never_float_a_dragged_tile_only_mod_f` (the seven
  snap triggers and the bottom edge, preview equal to the result; Shift; mod+F twice; the
  floating default mode), `placement::a_tile_dropped_where_no_tile_is_returns_to_its_leaf`
  (over nothing above a top panel's margin, over a bottom panel, over a layer surface,
  past the edge; a gap; over a floating window), `placement::every_tile_move_ends_tiled`
  (the app's move with Shift; snap, quarter, minimize and Escape during a drag; a window
  closing under a still pointer; no motion; the grab taken away),
  `decorations::a_bar_drag_of_a_maximized_tile_keeps_it_tiled`,
  `shell_protocol::the_layout_switch_floats_tiles_and_sets_the_default_mode` (Settings
  told, new windows follow, Settings' change shows in the switch, a repeat click),
  `workspace_shell::the_layout_shows_the_default_mode_on_every_workspace`.
- Changed (they encoded the old behaviour): `placement::snap_zones_shift_and_mod_f_float_instead`
  (replaced by the first new test), `placement::mod_f_tiles_a_moved_window_where_it_is`,
  `floating::client_move_request_floats_and_moves_a_tiled_window`,
  `floating::mod_drag_moves_and_resizes_without_reaching_clients`,
  `floating::moving_keeps_the_size_the_client_settled_on`, `focus::pointer_grabs_hold_focus`
  (Shift at release became mod+F during the drag),
  `shell_protocol::the_layout_switch_floats_and_tiles_everything` and
  `workspace_shell::the_layout_follows_the_shown_workspace` (replaced),
  sash-shell's `popover::tests::the_layout_switch` (a repeat click sends again).
- The layout property test's `DropDrag` now also drops with no pointer (about one in
  five drops away from home) and checks that a drop over no other tile's cell (outside
  the usable area: the generator's -200..4000 range) gives back the tree from before.
- Unchanged and still passing: the floating-window drags with zones
  (`decorations::a_bar_drag_moves_and_snaps_like_mod_drag`, snapping.rs, motion.rs).

## Profile picture reset and everywhere (owner, 2026-12-19)

The owner: Settings should be able to reset your profile picture to the default, and
the picture set in Settings must show on the lock screen and in the launcher ("right
now it's just the old one even if you have set a real one").

- Why the old one showed: the session shell never read a picture. The launcher's footer
  drew your initials only (`Launcher::account_row`), and the lock screen drew the
  initial on its gradient only: its picture code (`draw_picture`) read only the login
  screen's users (sash-greeter, which asks AccountsService once per login). Settings
  sets the picture through AccountsService (SetIconFile), which nothing in sash-shell
  listened to. The display name both show is still read once from /etc/passwd at shell
  start (unchanged here).
- One source everywhere: AccountsService's IconFile for your uid, read only from its
  own folder (/var/lib/AccountsService/icons/, the greeter's reader, now
  `greeter::data::picture_in` with the folder as an argument for tests): a plain
  absolute path, a regular file of at most 1 MiB, PNG or JPEG decoded to 256 px. No
  picture, an empty IconFile, a missing or unreadable file or a path elsewhere (such as
  ~/.face) is the default avatar (initials) in Settings, the launcher and the lock
  screen alike.
- sash-shell: `system::account_picture::AccountPicture`, one worker thread
  ("sash-account-picture") with its own system-bus connection (5 s timeouts), started
  only by main.rs (`AccountPicture::system(own_uid)`). It reads at start, then again on
  AccountsService's `Changed` signal on a user object, `PropertiesChanged` for
  org.freedesktop.Accounts.User, and org.freedesktop.Accounts appearing on the bus
  (NameOwnerChanged); a signal always decodes again, because AccountsService copies
  every picture to the same path. The shell also asks for a check when the launcher
  opens and when the screen locks: the file's path, device, inode, size and time are
  compared and it is decoded again only when they changed. A failed D-Bus read keeps
  what shows; an identical picture is not published again. The UI loop is woken with
  wake 18 (`shell::lock::PICTURE_WAKE`).
- On a change the launcher gets the picture (rebuilt and redrawn at once while open)
  and the lock screen too (`LockScreen::set_own_picture`; drawn in the avatar's circle
  under its hairline edge, the initial left out). The login screen keeps its own users'
  pictures and ignores this. The greeter's lock picture
  (/var/lib/sash/greeter/<uid>/) is the wallpaper, not the avatar: no conflict.
- Settings, Users page: "Reset picture" (named "Reset picture to the default") beside
  Change picture on your card, able to act only while your picture shows. It calls
  AccountsService's SetIconFile with an empty name, which (upstream user.c) deletes its
  copy and clears IconFile; the copy's bytes are read first (the same 1 MiB cap) and
  kept in Settings' memory only, and nothing is reset when they cannot be read. The
  reset takes effect at once; a row "Your picture was reset to the default" with Undo
  (named "Undo resetting the picture") follows, the keyboard goes to Undo, and Undo
  writes the bytes to a 0600 file in the runtime folder, sends it as a chosen picture
  is (shrunk to 256 px), deletes it, and the keyboard goes back to Reset picture. A
  failed Undo keeps the row (try again); leaving the page drops the bytes and the row.
  Notes: "Your picture could not be reset." and "Your picture could not be put back."
- Paths and pictures are the user's: never logged or recorded. No new crate, dependency,
  setting, protocol request or design value.
- Tests: sash-shell account_picture tests on a private dbus-daemon with a stand-in
  AccountsService (set, set again at the same path, cleared, a check finding a changed
  or missing file, the service arriving late, pictures outside its folder, too large or
  not pictures) and accounts.rs (set and clear through the stand-in); lockscreen tests
  (your picture and the default, goldens lock-avatar-picture-dark-x1 and
  lock-avatar-default-dark-x1; the login screen ignores it); tests/look.rs
  `the_launcher_with_your_picture` (golden launcher-picture-dark-x1, the reset footer
  equal to the default); sash-settings look.rs `resetting_your_picture` (goldens
  settings-users-picture-dark-x1, settings-users-reset-dark-x1), and
  settings-users-dark-x1 and settings-users-light-x1 re-blessed for the new button
  (disabled there: no picture). The search row "Reset picture" outlines your card.

## Screenshot tool to mockup 56 (owner, 2026-12-19)

The owner asked for a screenshot tool and gave mockup 56 ("Screenshot tool close-up with
dimensions"). Values in docs/design.md, "SCREENSHOT TOOL (mockup 56)".

- Keys (the mockup's Keys table): Print opens the tool, Shift+Print takes the whole
  screen at once, Alt+Print the window in use at once. This swaps what Print and
  Shift+Print did (CLAUDE.md "Screenshots, X11 apps and screen sharing" says Print the
  whole screen, Shift+Print a region): for the owner to confirm. docs/keybinds.md and
  Settings' shortcut list are regenerated from the table.
- sash-wm: Print still asks for a region picture (`Shot::Region`) and freezes the
  screen before anything of the tool is drawn, so nothing of the tool is ever in the
  picture. sash_shell_v1 version 21 adds:
  - `screenshot_window(identifier, x, y, width, height)`, sent right before a
    screenshot with id 0 and kind region (only Print's), one per window drawn on the
    shown workspace, topmost first, at most 64 (`screenshot::MAX_WINDOWS`), its frame
    in picture pixels clipped to the picture; never for an app's (portal) request and
    never while locked. The identifiers are the window list's own (the shell knows
    them already). This lets the tool ring the window under the pointer.
  - `take_window_screenshot(id, identifier)`: like `take_screenshot` with kind window,
    of that window; answered with `screenshot` (kind window) or `screenshot_failed`;
    id 0 is ignored; refused while locked, for an unknown identifier, or for a window
    not drawn on the shown workspace. Only the shell has the interface.
  The keybind ids, the window list and the capture module are otherwise unchanged.
- sash-ui: `Screenshot.windows` (`ShotWindow { identifier, rect }`, at most 64),
  `Ctl::take_window_screenshot`, `Ctl::can_take_window_screenshots`; `Ui::set_at`
  (moves a `Node::at` child; used to place the menu and the size once the bar is laid
  out).
- sash-theme: `SHOT_DARK` (black 45%) and `SHOT_HANDLE_EDGE` (black 35%), tested against
  the spec.
- sash-shell (crate::screenshot_tool and shell/screenshot.rs): the tool (bar, Options
  menu, Area / Window / Screen, handles, size, keyboard), the countdown and the card.
  - Capture with no delay cuts the frozen picture (Area, Screen) at once; Window closes
    the tool and asks sash-wm for that window alone (`take_window_screenshot`). With a
    delay the tool closes, the countdown counts in the bar's place (overlay layer, the
    keyboard only when clicked), then asks sash-wm again (`take_screenshot` region,
    cut by the shell, or screen, or the window) with an id of the shell's own
    (0x8000_0000 up; the portal's count up from 1).
  - The card replaces the banner for the keys and the tool: Open (Gallery, else the
    default app), Show in Files (file_manager.rs's route, the file chosen), Delete (the
    Trash, then Undo). The banner stays for failures.
  - What the tool keeps (mode, last area, delay, copy) lives in the shell's memory for
    the session; no setting.
  - Locking closes the tool, the countdown and the card and forgets the requests
    waiting; a picture arriving after that is dropped; a picture saved by the worker
    while locked is kept on disk but not shown or copied.
  - Saved as "Screenshot YYYY-MM-DD HH-MM-SS.png" (the mockup's name).
  - The portal's interactive screenshot keeps the old region selector.
- Not built (owner questions): Show the pointer and P (pictures never have the cursor;
  the capture module draws none); Save to (a folder chooser and a kept folder would be
  new state or a setting); dragging the picture out of the card into an app (a drag from
  a layer surface with the PNG); Delete as Trash with Undo instead of the mockup's
  "removes the file"; Escape during the countdown only while it has the keyboard (the
  mockup says Esc stops it, but the countdown must not take the keyboard from the
  screen it lets you use); the card's slide-in and the shadows; several screens
  (Sash has one output).
- Tests: sash-wm tests::screenshots `the_tools_picture_comes_with_its_windows`,
  `the_tool_takes_the_window_it_chose` (and the key swap in the others),
  keybinds `the_screenshot_keys`, tests::shell_app `screenshots_are_saved_copied_and_told`
  (Shift+Print saved, copied, the card's Open to Gallery; Print opens the tool, Escape
  closes it, a drag then Enter saves 200 x 100; locking closes it); sash-shell
  screenshot_tool unit tests (drawing, moving, resizing, the bar moving to the top, the
  keyboard alone, the menu, Window and Screen by pointer, the frozen picture cut, the
  countdown, the card); tests/look.rs `the_screenshot_tool` (goldens
  screenshot-tool-{area,window,screen,menu,empty}-{dark,light}-x1,
  screenshot-countdown-{dark,light}-x1, screenshot-card-{dark,light}-x1; no
  accessibility issue); sash-theme `the_screenshot_tool_tokens_are_the_spec`.

## Per-workspace layout, no bar on a lifted tile, Super+Shift+S (owner, 2026-12-19)

Four requests from the owner, all decided by the owner. Built in sash-wm, with comments
in sash-shell, one row's text in sash-settings and the generated shortcut list. No new
setting, no new protocol request or version, no new crate.

### No bar on a lifted tile

- A tile moved with the mouse (mod+left drag, a bar drag of a maximized tile, an app's
  own move) still floats for the drag (`float_in_place`, its sibling takes the space,
  `Drag::retile`), but is marked lifted (`WindowState::lifted`, set by `begin_drag` when
  `Drag::keeps_tile`). Server-side bars show only on windows that really float.
- While lifted, `floating_decoration` (and so `decoration()`, the drawing, the
  hit-testing, the title and the dim) is a tile's: the outline only, the radius and the
  dim as for any tile. `presentation()` keeps the tiled states and the size is the
  visible tile rectangle as before, so the lift sends the client no configure at all
  (the content never jumps); `place_floating` does not clamp a lifted tile to its
  limits (a tile may be under its client's minimum) and `adopt_client_size` leaves it.
- `end_drag` clears the lift before anything else, on every way a drag ends. A tile
  dropped is a tile again; one mod+F chose to float gets its bar with the release (one
  configure: the bar's height comes off the client). A mode change also clears it.
- Floating windows' drags keep their bar. Old replays (`old_drops`) never lift.

### Quick settings' Layout switch is per workspace

- Each workspace's `MonitorLayout::default_mode` is now that workspace's own mode: how
  new windows open there. `Workspaces` keeps `new_mode`, the monitor's default mode (the
  setting `default_mode`, unchanged on the closed list): the mode a new workspace
  starts in, the first one at boot included. `normalize` makes the empty workspace at
  the end in `new_mode` (before: a copy of the shown workspace's).
- `sash_shell_v1.set_layout` floats all or tiles all on the shown workspace as before and
  sets that workspace's mode (`MonitorLayout::choose_mode`, which marks it chosen); it no
  longer writes the setting (`set_default_mode_setting` is now only Settings' path and
  the debug toggle's). Session only: nothing is stored.
- `sash_shell_v1.layout` is the shown workspace's mode, sent when it changes: after
  set_layout, after a workspace switch (`workspace_shown` refreshes the shell), and when
  the setting reaches the shown workspace.
- Settings' default mode (`Workspaces::set_new_mode`) reaches only workspaces made after
  the change and the empty one waiting at the end, unless its mode was chosen with the
  switch; the workspaces in use keep theirs. Decided: the shown workspace takes it when
  it is that unused one (at boot, the first workspace).
- Float all and tile all by keybind still act on the shown workspace only and do not
  change its mode (as before: decided; the switch is the one way to choose a mode).
- The debug toggle (mod+Ctrl+D) toggles the setting (read from the settings value, no
  longer from the shown workspace).
- The XML descriptions of set_layout and layout say the new meaning (same version, as
  for the 2026-12-19 change before it).

### Default layout in Settings

- The Desktop and dock page's row "New windows open" is now "Default layout", detail
  "How new workspaces start; quick settings' Layout changes the shown workspace", found
  by "tiled floating tiling new windows workspaces". The key is still `default_mode`.

### Super+Shift+S

- mod+Shift+S (Super+Shift+S on a real session, Alt+Shift+S nested) opens the screenshot
  tool exactly like Print (`Action::Screenshot(Kind::Region)`), for keyboards without a
  Print key. The chord was free; global like Print; nothing while locked (no keybind
  is). docs/keybinds.md and Settings' shortcut list are generated from the table.

### Tests

- sash-wm tests::decorations `a_lifted_tile_has_no_bar_and_its_client_is_told_nothing`,
  `mod_f_during_the_drag_gives_the_bar_at_the_release` (a floating drag keeps its bar).
- Per workspace: tests::shell_protocol
  `the_layout_switch_floats_tiles_and_sets_the_workspaces_mode` (replaces
  `the_layout_switch_floats_tiles_and_sets_the_default_mode`), tests::workspace_shell
  `the_layout_switch_is_per_workspace` (replaces
  `the_layout_shows_the_default_mode_on_every_workspace`), layout::workspaces::tests
  `each_workspace_has_its_own_mode_and_new_ones_start_in_the_default` (new) and
  `monitor_settings_are_shared_and_bulk_actions_are_per_workspace` (the default reaches
  only the unused workspace), the workspace proptests (a Choose operation; the default
  mode op sets `new_mode`; the invariant: an unused, unchosen last workspace is in the
  default mode). tests::dnd, tests::window_size and tests::placement set the mode they
  need through `set_new_mode` or `choose_mode`.
- Keys: keybinds `the_screenshot_keys`, tests::screenshots
  `the_keys_ask_for_their_screenshot` and `nothing_is_taken_while_locked`.

## Apps that fit any window size (owner, 2026-12-19)

The owner: shrinking Settings vertically made everything overlap instead of scroll, and
System monitor and the other apps were worse. Tiling gives windows any shape (400 x 300,
2560 x 400), so every first-party app has to lay out at any size.

- The shared cause, in sash-ui's layout: every child rectangle was cut to its parent on
  both axes, so a child past a column's bottom got height 0 at the parent's bottom edge,
  while drawing used each widget's natural size. Everything that did not fit piled up at
  the bottom edge, drawn over each other; lists squeezed to width 0 still drew their
  icons. There was no scroll container (apps paged their own long lists).
- The mechanism (sash-ui):
  - A node has a `frame` (where layout put it: cut to its parent's width, so labels keep
    their ellipsis, never cut in height), a `clip` (set below a scroll container or where
    an ancestor did not fit) and `rect` = frame ∩ clip, what shows, used by hit-testing
    and damage. Drawing narrows the canvas to the clip and skips what is clipped away, so
    nothing draws over other content or outside its area: what does not fit is cut, never
    squashed. A child taller (or wider) than its row's cross axis is centred on it,
    whatever the row's alignment, so text sits where it did when children were squashed.
  - `Node::scrolls(key)` makes a container scroll vertically. Offsets are kept by key
    across page rebuilds and kept in range; a key gone from the tree is forgotten. The
    wheel scrolls the innermost container under the pointer that can still move that way
    (else the app gets `UiEvent::Scroll` as before). A keyboard focus move scrolls the
    focused widget and its ring into view; Page Up and Page Down scroll the container
    holding the focus by its height less 34.
  - The scroll bar is the long menu's: 3 px, the faint text tone, radius 1.5, 5 px in from
    the right, top and bottom (PROPOSAL: the inset), as long as the part shown, only while
    the content overflows.
  - Tests: `Ui::layout_issues` (no widget shown outside its parent or the window) and
    `Ui::fully_shown`.
- Per app (the declared minimum sizes are kept: they are sensible, and tiling can go
  below them; superseded, owner 2026-12-19: lowered with the collapsible sidebars, see
  "Collapsible sidebars"):
  - Settings (720 x 480): the page list and the page scroll; a new page starts at the top.
  - System monitor (720 x 480): the sidebar, the details pane and each resource page
    scroll; the details pane is left out (its button disabled) when the list would get
    under 233 (PROPOSAL); figure columns are dropped from the right so names keep 144
    (PROPOSAL).
  - Software (720 x 480): the sidebar and the page scroll (a new page starts at the top);
    the Discover banner leaves its picture out on a page under 34 + 270 + 34 + 144 + 118
    (PROPOSAL: 270 for the text and its buttons); the ratings card's head is its 23 px.
  - Files (720 x 480) and the file dialog (610 x 377): the sidebars and the details pane
    scroll; the pane is left out (its button disabled) when the folder would get under
    233 (PROPOSAL); a grid shows at least its heading and one line.
  - Gallery (720 x 480): the sidebar, the viewer's details and the editor's adjustments
    scroll; 13 px above "Set as wallpaper" when the details scroll.
  - Calculator (377 x 518): under the top row, the display and keys (and the converter)
    scroll.
  - Text Editor (640 x 400): already fitted (its text area scrolls itself); covered by
    the tests.
- Known limits: no sideways scrolling (under an app's minimum width the page is cut at
  its right); a window shorter than one grid cell in Files shows the cell cut; at very
  narrow widths Software's page is small while its 233 px sidebar keeps its width.
- Tests: per app, goldens at two small sizes (dark, scale 1) and a check over its main
  screens (Settings: every page) at 400 x 300, 640 x 400, 720 x 480, 900 x 300,
  2560 x 400 and 1280 x 360 that `layout_issues` is empty and, from the minimum width up,
  that Tab brings every control into view; sash-ui's tests/scroll.rs for the mechanism.

## Collapsible sidebars (owner, 2026-12-19)

The owner: Settings, Software, Files and the others should shrink further, by letting
the sidebar collapse. Built for every app with a sidebar, and the minimum sizes lowered
in both directions as far as each app's content allows.

- The state is shared: `sash_ui::sidebar::Sidebar` (pure, unit-tested). Docked beside
  the page; Hidden (the page takes the width); Over (in a narrow window, shown over the
  page). The window's width decides whether the sidebar and the page at its minimum fit
  side by side (`Sidebar::fits`); under that it collapses by itself and docks again when
  the window grows, unless the user hid it by hand. The toggle in a wide window hides or
  shows it (the user's choice); in a narrow one it shows it over the page or closes it.
  Every width rule that used the sidebar's 233 (details panes, figure columns, page
  widths, the Discover banner, the editor's minimap) now uses the docked width (0 while
  hidden or over), decided before the side panes so they cannot flap.
- The toggle: a 34 x 34 button with the chrome set's sidebar glyph (Tabler
  layout-sidebar), the overlay at 12% while the sidebar shows and 8% while hidden,
  named "Hide sidebar" or "Show sidebar" and pressed while shown; it never moves when the
  sidebar hides. Ctrl+B does the same in every app (the Text Editor already had it for
  the same action); it is taken before the widgets, so in a text field it types nothing
  and the focus stays there. Nothing else used Ctrl+B in these apps.
- Over the page: the sidebar at its own width with a 1 px hairline on its right edge,
  on the popover surface (the menus' and dialogs'), full height under the toolbar, no
  scrim; the page under it is inert. The focus goes to the chosen page's row. It closes
  on choosing a page (or any other control), on Escape (which it takes before the app's
  other uses of Escape; the focus returns to the toggle) and on a press on the page
  beside it (that press reaches nothing). A window grown wide enough docks it.
- The user's choice: Files keeps it in its 0600 state file (`sidebar=on|off` in
  remember.rs, written only when hidden or shown by hand); every other window keeps it
  for the session (no new state files).
- Per app (minimum window size; collapses under; where the toggle sits):
  - Settings: 480 x 300 (every page keeps a readable label beside its control; the
    Lock screen's blur row is the tightest; at 400 the accent colours are cut); under
    705 (a page of 472, so a page is never narrower docked than hidden at the minimum);
    the toggle at the window's top-left (13, 13): beside the search field while docked,
    in a 47 px band above the page card while hidden. It is the last tab stop (it lives
    on the layer above the page so it stays put; the VM script's three Tabs to the Light
    card are unchanged); Ctrl+B reaches it from anywhere.
  - Software: 425 x 300 (the toolbar's buttons, 281 with padding, and a search field of
    144); under 611; first in the toolbar.
  - Files: 506 x 340 (the toolbar's 8 buttons, 362, and a path bar of 144; 340 high for
    the tab row, toolbar, status line, a heading and one grid cell); under 611; first in
    the toolbar. The list's details pane now also waits until the list's columns and 144
    of names fit (with the sidebar hidden, 640 x 400 gave the Name header 0 px).
  - File dialog: 548 x 340 (9 toolbar buttons with Save's New folder, 404, and a path
    bar of 144); under 611; first in the toolbar. Save's footer goes to two rows under
    700 (it needs 700 in one row, so it was already cut at the old 610 minimum). Escape
    with the sidebar over the folder closes only the sidebar. Session only.
  - Gallery: 440 x 300 (the library's search field keeps 144; the viewer's stage needs
    415); under 611; first in the library's toolbar (the viewer and the editor have no
    sidebar, Ctrl+B does nothing there). The viewer's details pane is left out (its
    button disabled) under 716 (the stage at 415, a line, the 300 pane), as in Files and
    System monitor.
  - System monitor: 564 x 300 (the toolbar's controls, 420 with padding, and a search
    field of 144); under 611; first in the toolbar.
  - Text Editor: 420 x 300 (the find bar's fields narrow down to 89 with the window, 120
    at 420); under 611 (a text area of 377); the toggle where it was in its top row. The
    unsaved-changes question and the menu now scroll in short windows.
  - Calculator (no sidebar): 300 x 300 (the keypad's four columns); it still opens at
    377 x 518.
- Tests: per app, the toggle by click and by Ctrl+B (also in a text field), collapsing
  at the threshold and docking again, a hand-hidden sidebar surviving resizes (Files:
  read back by a new window), the overlay (focus, Escape, a page chosen, a press beside
  it, docking when grown), the fit checks from 360 x 300 and the new minimum up in each
  state (docked, hidden, over), and goldens at the minimum size with the sidebar
  collapsed and over the page (dark, scale 1). Goldens of the docked windows were
  re-blessed where the toggle now shows in the toolbar.
- Known limits: under each minimum width pages are still cut at the right (no sideways
  scrolling); Gallery's editor is cut under about 900 wide (it was already at 720; not in
  the fit test); Settings' fit check does not catch rows squeezed sideways, so 480 was
  chosen by looking at every page.

## Scroll speed (owner, 2026-12-19), as built

- A new key on the closed settings list, `pointer.scroll_speed`: 50, 75, 100, 150, 200
  or 300 percent, default 100. Settings > Keyboard and mouse > Mouse has a "Scroll
  speed" step slider (Slowest, Slower, Normal, Faster, Much faster, Fastest), shown while
  a mouse or a touchpad is present.
- sash-wm scales every wl_pointer axis frame it delivers (seat.rs `scaled_scroll`): the
  continuous amounts and the wheel's 120ths alike, so every client follows it (Sash's
  apps, other Wayland apps, X11 apps through Xwayland). mod+scroll (workspaces) reads the
  unscaled frame. 100 leaves the frame untouched.
- Sash's apps (owner, 2026-12-23: the setting did not seem to reach them): they read only
  the raw amount, 15 px a notch, and their row lists moved one row an event whatever it
  was. sash-ui now counts a wheel's notches (`input::scroll_travel`: 55 px each at 100%),
  keeps what is less than a pixel, and gives row lists `Ui::wheel_rows`.
- Known limit: clients older than wl_pointer version 8 get whole wheel steps
  (axis_discrete), so a slower speed reaches them through the smooth amount only.
- Tests: tests/scroll_speed.rs (a window gets 10 scaled to 5, 20 and 30; only the stops
  are accepted; 120ths scaled); sash-settings look (the slider sends 150).

## Smooth scrolling (owner, 2026-12-26), as built

- A new key on the closed settings list, `pointer.smooth_scrolling` (on, off; default on),
  under Scroll speed in Settings > Keyboard and mouse. sash-wm only keeps it and sends it:
  the wheel events every client gets are the same. Values: docs/design.md, "APPS AT SMALL
  WINDOW SIZES", "Smooth scrolling".
- The shared piece is `sash_ui::scroll`. `Glide` is one axis on its way: its target is
  where it scrolled to, at once; what is drawn is that less what is left of its steps.
  `sash_ui::app` applies the settings and tells a wheel's notch from a finger; the apps
  do nothing for it. A tree with no runtime (a test) jumps unless it asks to glide.
- Logic never waits: a scroll container is laid out at its target; a glide only shifts
  what is drawn in it, by whole physical pixels, and moves no text by a fraction. What
  the pointer hits is what is drawn: hover and presses go through the same shift, and a
  press ends the glide where it is, so the release lands on the same widget.
- Lists that build only the rows that show (`Ui::place_rows`): the list says its rows'
  heights and the first row, and gets the range to build (the rows seen on the way too);
  `follow_rows` and `roll_rows` scroll it, `row_at_top` and `rows_stale` say after an input
  or a frame whether it must be built again. Files, the file dialog, Gallery, System
  monitor, the Calculator's history, long menus and the Text Editor's sidebar use it. The
  Text Editor's text holds two `Glide`s of its own.
- Unchanged, each a step and not a page: tabs in a bar, the month under the calendar
  popover's wheel, sliders, the volume wheel, mod+scroll. The Text Editor's minimap and an
  event dragged to an edge follow the pointer.
- Fixed on the way: in Files a wheel could not scroll past the focused item while the pill
  covered it.
- Tests: sash-ui scroll.rs and tests/glide.rs (a clock of their own), one in each app with
  tests/support/gliding.rs (a glide ends on the picture a jump gives), sash-wm
  tests/scroll_speed.rs, sash-settings look.
- The Terminal's history glides too, but rests on whole lines only. The engine is at its
  place at once; `Picture::set_away` draws the lines on the way, one more than fit while
  the first and the last show in part. A press ends it on the whole line that keeps the
  line seen under the pointer. Not in full-screen programs or while selecting; a
  touchpad still goes line by line.
- Made for it: Gallery keeps its tiles' pictures as scaled (64 MiB at most, the longest
  unused go first) and scales a new row's on several threads; sash-ui keeps the last
  shaped labels (never what is typed) across rebuilds; opaque and clear stretches of
  pictures, icons and text are blended eight pixels at a time.
- Time for one gliding frame, page work and drawing the whole window (release, headless,
  the owner's computer while others were building, 600 frames of quick spins; p50 / p95 /
  p99 in ms; a frame at 240 Hz is 4.17):

  | | 1100 x 700 | 2560 x 1440 | 5120 x 1440 |
  |---|---|---|---|
  | Settings (Appearance) | 1.28 / 1.37 / 1.43 | nothing scrolls | nothing scrolls |
  | Files, list, 1000 files | 0.41 / 0.59 / 0.79 | 1.19 / 1.60 / 1.88 | 3.95 / 4.83 / 5.28 |
  | Files, grid, 1000 files | 0.40 / 0.58 / 1.09 | 1.43 / 2.93 / 5.25 | 5.65 / 8.58 / 13.86 |
  | Text Editor, a long file | 1.20 / 1.29 / 1.33 | 2.91 / 3.31 / 3.76 | 5.29 / 6.17 / 6.53 |
  | Gallery, 600 pictures | 1.10 / 2.34 / 3.98 | 3.25 / 4.95 / 6.20 | 7.84 / 10.96 / 17.45 |
  | Terminal | 1.64 / 1.72 / 1.87 | 2.21 / 2.65 / 2.98 | 4.40 / 5.39 / 6.06 |

  Before the work above Gallery took 15.5, 42.5 and 76.4 (p50) and Files' grid 1.0, 4.7
  and 13.4. Known limit: one window over the whole 5120 x 1440 does not make every frame
  at 240 Hz in the Files grid, Gallery, the Text Editor and the Terminal; the motion goes
  by time, so it takes as long with fewer pictures. Moving the pixels already drawn and
  drawing only the new strip is not built. sash-wm's upload of the frame is not in these.

### Files scrolls like the others (owner, 2026-12-26)

- The owner found Files' scrolling worse than the other apps'. Measured as the real
  program under sash-wm (`tests/scroll_run.rs`, ignored, needs a GPU: a real wheel, glass
  on, a fresh app each time, a made-up folder with 4000 x 3000 photos), Files next to
  Settings. The table above had missed it: its folder had one kind of file and its icons
  were already looked up.
- What it was: the icon theme was searched again for every item, each time the window was
  built; the whole window was built again for each row that came to show and each
  thumbnail that arrived; a notch went one or two rows (138 or 276 px of icons, 55 in a
  page), unevenly; thumbnails were made one after the other and only once their row
  showed; their shadows were worked out anew each frame; a window's ground was painted
  three times over.
- As built: `IconLoader::has_named` keeps its answers (until the theme or the app list
  changes); Files builds the rows that come and takes away the ones that go
  (`follow_lines`, `Ui::place`), and a thumbnail replaces only its icon (`show_pictures`);
  `Ui::scroll_rows` scrolls a row list by the wheel's pixels (Files and its
  dialog); three threads make thumbnails, the ones that show first, then a screen
  further each way, 1024 kept; `Canvas::box_shadow` keeps its masks;
  `Canvas::clear_later` clears only what the first fill does not cover.
- It was not the blur (sash-wm blurs nothing again while a list scrolls), nor the damage
  (only the list's area is drawn and uploaded, as in Settings).
- Work for one frame of a fast spin (30 notches 12 ms apart) in a folder of 1000, median /
  worst in ms, before and after (a frame at 240 Hz is 4.17):

  | | 900 x 600 | 1400 x 900 | 2560 x 1440 |
  |---|---|---|---|
  | Settings (Keyboard), before | 1.6 / 2.0 | 3.1 / 4.0 | nothing scrolls |
  | Settings (Keyboard), after | 0.7 / 1.4 | 1.1 / 2.9 | nothing scrolls |
  | Files, icons, before | 5.3 / 23.1 | 38.1 / 73.3 | 143.4 / 273.0 |
  | Files, icons, after | 0.5 / 1.6 | 1.2 / 2.9 | 6.9 / 10.3 |
  | Files, list, before | 1.8 / 13.2 | 4.7 / 20.9 | 22.9 / 38.6 |
  | Files, list, after | 0.6 / 2.0 | 1.1 / 3.3 | 3.3 / 8.4 |

- Gallery's timeline is unchanged: it still goes one or two rows of tiles a notch (40 of the
  wheel's 55 a row).
- Known limits: at 2560 x 1440 and above a very fast spin through icons may still miss
  frames at 240 Hz; the file dialog still builds its whole window for a new row. Moving
  the pixels already drawn is not built: what is left is mostly the new rows.

## Multi-monitor build plan (2026-12-19)

- docs/multi-monitor-plan.md turns section 5 of docs/display-workspaces-investigation.md
  (M1 to M4) into buildable steps: a per-file inventory of single-output assumptions,
  the data model (monitor-local layouts plus an origin; settings keyed by connector
  name), behaviour rules with recommendations, sash_shell_v1 version 22 with a
  per-output object, sub-steps M1.0 to M4.3 with their tests, risks, the CLAUDE.md rules
  it would change, and 14 questions for the owner. Planning only; nothing is built.

## Multi-monitor M1 (headless), as built (2026-12-19)

docs/multi-monitor-plan.md steps M1.0 to M1.9, the owner's 14 answers as recommended.
Real DRM with several connectors (M2) and hotplug (M3) are not started: the DRM backend
still drives one connector exactly as before, and the nested backend one output unless
the debug split below is asked for.

### Model (M1.0, M1.1)

- `sash-wm/src/monitors.rs`: `Monitor` (an id, its output, an origin, its own
  `Workspaces`, layer surfaces, presentation state), the left-to-right arrangement with
  tops aligned (in the order outputs were added; the first is the primary), the outer
  edges of the arrangement, `index_at`, `clamp_to_union`, `toward` and `wrap_to`.
- Option A coordinates: every layout is in its monitor's own coordinates from (0, 0);
  global = origin + local. Only the pointer, drags, the Space (wl_output enter and leave)
  and X11 use global coordinates.
- `Windows` dereferences to a monitor's layout: the one being drawn (`windows.view(m)`,
  a guard), else the focus monitor (the one holding the keyboard's window). Every
  single-output call site (`windows.layout`) is unchanged and means the only monitor
  with one output. The active monitor (last real input) is kept apart: placement,
  layer surfaces with no output, workspace keys and the switchers use it.
- Redraws are asked per output (a bitmask); frame callbacks come from a window's own
  monitor, or from an output it overlaps when its own one has not presented for 1 s; a
  hidden output sends none. The headless harness takes N outputs
  (`Harness::new_with_outputs`), each with its own presenting flag and frame count.

### Behaviour (M1.2 to M1.6)

- The pointer crosses shared edges and is clamped to the union of the outputs; snap
  triggers fire on outer edges of the arrangement only; hit-testing and sloppy focus
  work over every monitor; pointer locks and confinements hold in global coordinates.
- New windows open on the active monitor (the pointer counts for the insertion rule
  only when it is on that monitor); dialogs on their parent's monitor; an activation
  token remembers the active monitor when it was made and a window it activates (opened
  after the token) moves there. A layer surface with a null output goes on the active
  monitor and reserves only there; 32 per monitor.
- mod+arrows cross to the touching tile on the next monitor and wrap across the
  arrangement; mod+Shift+arrows move a tile across a shared edge (into the target
  monitor's insertion rule) or move a floating window to the monitor that way (same
  place relative to the usable area); new mod+Ctrl+arrows focus the monitor that way
  (its most recently focused window; an empty monitor takes the active role with no
  window focused; wrapping at the edge of the arrangement like mod+arrows, owner
  2026-12-19, built in M1.8b). Workspace keys and mod+scroll act on the active monitor.
  Fullscreen is per monitor.
- Floating drags move to the monitor under the pointer; a dragged tile released over
  another monitor tiles there by the insertion rule; the preview is drawn on the
  pointer's monitor. A window reaching over a shared edge is drawn on the neighbour too
  (not hit-testable there). The preferred and fractional scale follow the window's own
  monitor and are resent when it moves. wl_surface enter and leave come from the Space.
- The lock: one lock surface per output (a second for the same output is a protocol
  error); each is configured to its monitor's size; with several monitors `locked` is
  sent only after every lit output presented a frame with its own lock surface (a locker
  covering some outputs is never confirmed; one monitor is unchanged). The keyboard
  goes to the active monitor's lock surface. Idle screen-off and night light are one
  global setting applied to the (one) DRM output as before.

### Protocol and shell features (M1.7)

- sash_shell_v1 version 22: `get_output(wl_output)` makes a `sash_shell_output_v1`
  (version 1). Events: connector, number, primary, active, workspaces, layout, window,
  window_left, screenshot, screenshot_window, then done (diffs only after the first
  done). Requests: activate_workspace, set_layout, move_to_workspace (moves the window to
  that monitor), take_screenshot, destroy. The old sash_shell_v1 events and requests
  mean the primary (`window_workspace` is still sent for every window).
- Alt+Tab lists the shown workspace of every monitor, most recently focused first (a
  global focus stamp); Super+Tab and its glimpse act on the active monitor.
- Screenshots: Print (the tool's picture) asks every monitor; Shift+Print the active
  monitor; Alt+Print the window's monitor. The primary's picture goes through the old
  events, the others through their output object. Real backends render monitor 0 only
  (M2); screen capture (ext-image-copy-capture) is not per monitor yet.
- The recorder's layout snapshot gets `monitors` (global rectangles) and
  `focus_monitor`, only with several monitors; bundles without them replay as one
  output, bundles with several are refused by the replay with a message.

### sash-ui and sash-shell (M1.8, part)

- sash-ui: `OutputId`, `OutputInfo` (connector, number, primary, active) and
  `Event::Outputs` (on every change, from wl_output and sash_shell_output_v1);
  `PanelSpec::output` (None: sash-wm's choice, the active monitor); the session lock makes
  a lock surface for every output, the main one (the password field) on the active
  output, the rest told with `ShellEvent::LockSurfaces` before `Locked`.
- sash-shell: a wallpaper on every output (the first keeps the desktop items); banners
  and the screenshot tool (its frozen picture is the primary's) on the primary; the
  lock's other surfaces draw the wallpaper (or the stand-in), nothing of the session. The
  launcher, OSD and both switchers are made with no output, so they open on the active
  monitor.
- Not built in M1.8 (built in M1.8b, below): a dock and edge strip on every monitor,
  goldens of a second dock at scale 1.5, the password field moving with the pointer
  between lock surfaces, Identify per output, the screenshot tool over every output.

### The shell on every monitor (M1.8b), as built

- sash-ui: the per-output events reach the app as `ShellEvent::OutputWorkspaces`,
  `OutputLayout`, `OutputWindow`, `OutputWindowLeft` and `OutputScreenshot` (with the
  windows drawn on Print's picture of that monitor); `Ctl::activate_output_workspace`,
  `set_output_layout`, `move_to_output_workspace` and `take_output_screenshot` go to that
  output's object; `Ctl::surface_output` says which output a lock surface is on.
- A dock on every monitor (shell/docks.rs): each has its own surface (named for its
  output), edge strip while `dock.autohide` is on, hover, hide timer and drawn glide
  (sash-wm keeps one glide per dock surface). The same pins and order (a move on any
  dock is saved and reaches the others at their next update), size and side; the tray
  only on the primary's dock; each dock's workspace chips are its monitor's, and a chip
  switches that monitor. Every dock lists every monitor's windows: a window on its own
  monitor's shown workspace has the dot, any other the hollow dot. A click on an app
  prefers a window shown on its own monitor (sash-wm focuses it there). A menu, a
  popover and a tile drag belong to the dock they came from: quick settings opens over
  that dock, on its monitor, and its Layout switch acts on that monitor; the menu's
  "Move to workspace N" lists and uses that monitor's workspaces; the launcher from a
  dock's tile opens on that dock's monitor (by its key, on the active monitor). A
  window's minimize target is its tile on the dock of its own monitor (sash-wm shifts a
  tile on another monitor's dock into the window's coordinates). A monitor that goes
  takes its dock (and anything that dock held open); a new primary gets the first dock
  again.
- The lock screen follows the active monitor: when the pointer (and with it sash-wm's
  keyboard focus) goes to another monitor, the lock screen (its view, what is typed,
  any message) moves to that monitor's lock surface and the one it left shows the
  wallpaper, as every other monitor's does. Superseded (owner, 2026-12-20): the others
  show the clock, below.
- The other monitors' lock surfaces show the clock (owner, 2026-12-20): a clock view
  (`LockScreen::clock_view`, lockscreen.rs) per other lock surface, made when the surface
  is configured (only lock surfaces have an output in sash-ui, so the shell knows them
  before `locked` lists them, and the clock is in the frame sash-wm waits for). It is the
  lock screen's idle view built with only the empty status row's room, the date (as the
  look says) and the time, laid out by the same code: the time and the date are exactly
  where the lock screen puts them for the same look and size (top, middle, bottom left;
  a test compares the rectangles). No status, notifications, widgets, media card, avatar,
  hint, field or power buttons, nothing focusable, no glass (so no blur is made for it),
  no input routed to it, no animation. It takes the look the lock screen was made with
  and draws the same picture: the preset's own once decoded, else the desktop's, the
  same pixels by reference (never copied); on a monitor of another size the stand-in, as
  the other monitors' wallpapers (known limit). The minute's tick updates every clock
  and redraws only those whose date or time changed (0 frames in between); a theme or
  picture change redraws them. When the active monitor changes, the surface the lock
  screen leaves gets a clock view and the one it goes to drops its own. Unlocking (or a
  refused lock) drops every clock with its surface. Goldens:
  `lock-other-clock-top-date` and `lock-other-clock-bottom-left-teal`
  (sash-shell/tests/golden). No new design values.
- The screenshot tool over every monitor: Print freezes each monitor and the shell puts
  a tool over each picture (the primary's may come first or last). The tool on the
  active monitor is in use: only it has the bar and the keyboard's input; the others
  show their picture dark. The pointer coming to another monitor makes its tool the one
  in use (taking the mode, delay and copy options), except in Area mode while an area
  is drawn, where only a press there does (it starts a new area; the old one goes).
  Area and Window take from the monitor where they were chosen, Screen the monitor under
  the pointer; a delay counts down on that monitor and takes it again there. An area
  across two monitors is not possible (left out). The remembered area is kept for the
  primary's picture. Shift+Print and Alt+Print of a monitor other than the primary are
  kept too (they came on its output object and were dropped before).
- Identify shows each monitor's own number on that monitor for 2 s (one card with one
  monitor, as before).
- mod+Ctrl+arrows wrap across the arrangement like mod+arrows.
- sash-wm: a layer surface's and a lock surface's preferred and fractional scale are
  sent again once the surface has its monitor (they were sent at the active monitor's
  scale when the scale objects were made, before the role).
- Tests: `tests/shell_monitors.rs` (two docks, the tray on the primary's only, the second
  at scale 1.5, a window's tile and minimize target on its own monitor's dock, a chip
  switching that monitor only, quick settings over the second dock; the tool on both
  monitors following the pointer, Escape closing both, Screen taking the second
  monitor's picture; Identify on both), the two-monitor lock test (the field moves to
  the second monitor and back and unlocks there), the mod+Ctrl+arrows wrap; the golden
  `dock-second-dark-x1.5` (looked at).

### Property tests (M1.9)

- `tests/multi_monitor.rs`: random arrangements of 1 to 3 monitors (four sizes, scales
  1, 1.5, 2) with random operations (pointer moves, mod+arrows, mod+Shift+arrows,
  mod+Ctrl+arrows, mod+F, mod+drags, workspace keys, windows opening and closing); after
  each step: every monitor's layout invariants, each mapped window on exactly one
  monitor and overlapping it, the pointer on a monitor, the focused window on the focus
  monitor. 24 cases in the normal run; the long run (ignored by default) took 1000
  cases of up to 60 operations in 109.9 s (debug build). A fuzz test drives the
  sash_shell_output_v1 requests with the cross-monitor keys (24 cases).

### Debug: the nested window split into outputs

- Debug builds only: `SASH_DEBUG_OUTPUTS=2` or `3` splits the nested window into that
  many equal outputs side by side ("nested", "nested-2", ...), each drawn in its own
  coordinates and cut to its slice; the host pointer covers the whole window. Every
  slice takes the first output's scale; orientation is not applied to the split (known
  limit). tools/check-release.sh proves the name absent from release builds.

## Drives everywhere, as built (2026-12-19)

Owner, 2026-12-19: "detect pretty much everything (besides efi partitions, windows
recovery partitions etc.), mounts on click and asks for a password if needed"; a
notification when a drive is plugged in. Supersedes the F3 drives bullet where they
disagree.

- What shows (sash-files/src/drives.rs, `read` and `plumbing`): every UDisks2 block with
  a Filesystem interface, internal partitions too, mounted or not (the old "a
  HintSystem block only when mounted" is gone). Left out as system plumbing:
  `HintIgnore`; loop devices (the Loop interface: snaps, images); swap (Swapspace, or
  IdType swap); GPT types EFI system, BIOS boot, Microsoft reserved, Windows recovery,
  Linux extended boot (XBOOTLDR), Linux swap, Apple boot, ChromeOS firmware and kernel;
  MBR types 0xef, 0x27, 0x12, 0x82, 0x84, 0xde; a GPT partition with attribute bit 0
  ("required by the platform": OEM recovery); a FAT filesystem of at most 1 GiB labelled
  EFI, ESP or SYSTEM on an internal disk (ESPs without their type); anything mounted at
  a system place (/, /boot, /boot/efi, /efi, /home, [SWAP], or under /boot, /efi, /usr,
  /var, /opt, /nix, /gnu, /snap, /var/lib/snapd). A locked LUKS container has no
  filesystem and does not show; its unlocked cleartext block shows (on no drive, so no
  eject). A drive mounted elsewhere (an fstab mount at /mnt/build) shows mounted. At
  most 16, sorted by object path, as before. `Drive` gained `disk` (the UDisks2 drive
  object, hidden in a `DriveId`), so a stick's partitions can be told apart from other
  disks.
- No polling: the drives thread asks its backend to `watch` (UDisks2: match rules on
  the read connection for ObjectManager's InterfacesAdded and InterfacesRemoved on
  /org/freedesktop/UDisks2, PropertiesChanged under it, and NameOwnerChanged for
  org.freedesktop.UDisks2; one "sash-drives-signals" thread per rule). A signal pokes
  the thread (one poke waits at a time, the rest of a burst folds into it), which
  waits 30 ms (SETTLE) and reads GetManagedObjects once, sending a list only when it
  changed. The 2 s POLL remains only while signals cannot be heard or the last read
  failed. Dropping the handle ends the thread even while signals are still heard (the
  signals' way in is given up on drop).
- Mounting: never by itself, only a press (Files' row, the notice's Open). Every call
  passes `auth.no_user_interaction: false`, so the session's polkit agent (sash-shell,
  P1) asks for the password where the system wants one. `Udisks::mount` returns
  `Failure` (Cancelled for UDisks2's NotAuthorizedDismissed or Cancelled, NotAuthorized
  for NotAuthorized, NotAuthorizedCanObtain, D-Bus AccessDenied or
  InteractiveAuthorizationRequired, Failed otherwise), compared by the D-Bus error name
  only; errors are never formatted. Files says "The drive was not opened" (a dismissed
  prompt, as a plain notice), "The drive was not opened: the system did not allow it."
  or "The drive could not be opened." The "no polkit agent" known limit is removed.
- The plug-in notification (sash-shell): `shell/drives.rs` runs sash-files' drives
  thread on UDisks2 (main.rs only; tests pass a stand-in or nothing) and
  `drive_notes.rs` keeps the books. A block that is removable or on USB and was not in
  the previous list gets a notice, one per disk (a stick's second partition adds none);
  drives in the first list, internal ones, and drives that come while the screen is
  locked (or locking) get none. The notice is one of the shell's own notes (ids from
  the screenshot notes' range, so its signals go nowhere): "Files", the drive's name,
  "A drive was connected", the drive-removable-media icon, Open (the default action)
  and Eject, 5 s like other banners; Do not disturb and the calendar's list treat it
  like any note. A notice whose drive goes away is closed. Open on a mounted drive
  shows its folder at once; otherwise it mounts the block (the same password rules),
  then shows the folder, through the folder's default app as "Show in folder" does
  (Files through sash-wm's sash_files_v1, else the app with the press's activation
  token). Eject unmounts every filesystem of the disk and powers it off (as Files does),
  then a note "It can be removed now" (or "It could not be ejected. Close what uses it
  first"); a failed Open says why ("It was not opened", "... the system did not allow
  it", "It could not be opened"). Nothing is opened or said while locked.
- Not built / known limits: unlocking LUKS (locked containers stay hidden, no
  notification); a drive that comes while locked is not announced after unlocking;
  UDisks2 that is not on the bus when the shell starts and comes later announces the
  removable drives present then; the mount call's timeout stays 120 s (ACTION_TIMEOUT),
  so a password prompt left open longer ends as a failure; no Unmount button for a
  non-removable mounted drive (as before).
- Tests: sash-files/src/drives/tests.rs (a made-up UDisks2 on a socket pair: the
  filter over a system disk with root, swap, ESP, MSR, Windows recovery, OEM recovery,
  Windows data, an unmounted internal ext4, an fstab mount at /mnt/build and /var, an
  MBR disk with an ignored block, an MBR ESP, a refused and a dismissed mount, a USB
  stick, a snap loop device, a locked LUKS container and its cleartext block; plumbing
  types; mounts allow interaction; refusals; signals bring a stick plugged in, mounted
  elsewhere and pulled out with no poll; the worker polls only without signals, reads
  once per burst and ends when dropped); sash-shell's drive_notes tests (new removable
  only, one per disk, nothing while locked, Open mounts then opens, refusals said,
  Eject then said); sash-wm's shell_app test `a_plugged_in_drive_gets_a_notice_that_opens_it`
  (no banner for drives at start or an internal partition, one banner for a two-part
  stick, Open mounts its first partition and Files gets the path through sash_files_v1,
  the banner goes when the drive is pulled out). The Devices section's look did not
  change (files-drives-dark-x1 passes unchanged).

## Multi-monitor M2 and M3, as built (2026-12-20)

docs/multi-monitor-plan.md steps M2.0 to M2.4 and M3.1 to M3.3 (the owner's 14 answers
as recommended). Built and tested headless only: nothing ran on a real display. The
owner's checklist is docs/multi-monitor-hardware.md; until it is run, M2 and M3 are
"built, not verified on hardware". M4 (Settings > Displays arrangement and the
per-display page) is not started; it needs its design values first (question 11).

### DRM: one head per connector (M2.0 to M2.3)

- `backend/drm/mod.rs`: `Drm` keeps what the device shares (session, device, GBM,
  renderer, libinput, the session tracker, the merged re-check, renderer recovery, the
  fault injection) and a list of `Head`s, one per driven connector: its connector and
  name, mode, `DrmCompositor` (its CRTC), output, pacer, refresh, queued frame, idle
  frame callbacks, cap timer, modeset and blank flags, the modes Settings may choose, a
  pending revert, its flip watchdog and its night light ramp. Timers name their head by
  connector, so a head removed meanwhile is skipped.
- `backend/drm/heads.rs` (pure, unit tested with made-up connectors and the owner's
  card as tools/drm-probe.py lists it): the connector order (connected with modes, by
  connector id; the first at startup is the primary), CRTC assignment (augmenting
  paths in connector order; a free CRTC first; a lit head keeps its CRTC), choosing
  modes together (each head walks its M9 candidates with the heads before it fixed; a
  head with none left is dark, the others keep theirs; one head is the M9 validation
  exactly), and the re-check's per-connector actions.
- Startup: every connected connector, each with the mode kept for it (or the plain
  `monitor.mode` for the primary until it is kept per connector) tried first, then the
  M9 rule's candidates; `--mode` (debug) applies to the primary only. Each candidate
  passes its own TEST_ONLY commit and, with several heads, one combined TEST_ONLY commit
  of the whole state (only those heads lit, a dumb buffer on each primary plane, every
  other CRTC, connector and plane off). Whether the driver takes combined commits is
  checked once with the first head alone; if not, it is logged and each head is tested
  on its own. No head passing: the display is left untouched and sash-wm exits with the
  M9 message (one display: the same text as before). The device state is reset once,
  after the choice. Outputs are created in connector order with that order as their
  arrangement order.
- `SASH_DEBUG_REJECT_MODES` entries may name a connector (`DP-1:2560x1440@144`); one
  without fails that mode on every connector (debug builds only, as before).
- Rendering: a redraw request draws one head whenever anything asks (as before);
  with several, each head whose monitor's redraw bit is set (`take_redraw_on` is no
  longer test-only). Each head draws its monitor (`render::monitor_elements`) at its
  own scale; the cursor (the arrow or a client cursor surface) only on the head under
  the pointer, so only that head's cursor plane holds it. Page flips are routed by
  CRTC; presentation feedback, frame callbacks, lock presentation and idle callbacks
  are per head. Screenshots: the primary's head serves `screenshot::serve`, the others
  `serve_on`; the recorder's frame screenshot is the primary's.
- Recovery: one renderer, so a rebuild resets every head's buffers and the retry
  redraws every active head; each head has its own flip watchdog feeding the one
  recovery episode.
- Night light sets every head's ramp (true if any can be warmed); screen off turns
  every CRTC off (each after its pending flip) and any input turns them all on with a
  full modeset; a session pause stops every head and restores daylight on each CRTC; a
  resume resets each head's state, applies each head's pending revert and redraws all.
- Dark outputs: with one head the whole output as before (`set_output_dark`); with
  several, per monitor (`set_monitor_dark`): the lock is confirmed at once only when
  every monitor is dark, and a monitor going dark may complete a pending lock.

### Settings per connector (M2.4)

- display_mode.rs keeps what each output's backend reported (`OutputModes`: modes,
  current, recommended, connector kind, panel size, and whether it is a real display
  whose values are kept). `SetMode` takes the output's name.
- Keys: `monitors` (sent only: the connected outputs in arrangement order, comma
  separated) and per output `monitor.<connector>.modes`, `.current`, `.recommended`,
  `.mode` (the kept choice), `.scale`, `.transform`, `.connector`, `.size_mm` and
  `.number`; Settings sets `monitor.<connector>.try`, `.scale` and `.transform` (only
  for a connected output; a display that is not there is an unknown key). The plain
  `monitor.*` keys stay the primary's alias; `monitor.try` and `monitor.trial` stay
  single. Sent at bind and again when a display comes or goes.
- One trial at a time covering every display changed (a part per output: its mode, its
  scale, its transform, each with the value to go back to); keep saves every part, the
  timer or revert puts every part back. A display unplugged during a trial drops its
  part.
- The state file: `monitor.<connector>.mode`, `.scale` and `.transform` lines (a
  connector of at most 16 ASCII letters, digits and '-'; at most 16 connectors; bad
  values ignored), saved only for real displays (DRM); nested and headless outputs
  keep nothing per connector. The primary's kept values also go to the plain lines.
  Migration: on the first start with a real primary and no per-connector line, the plain
  values (when not the defaults) are copied to the primary's connector.
- The kept scale and orientation are applied at startup to every display with kept
  values (and the primary), and when a display is plugged in.

### Hotplug (M3)

- The merged re-check (200 ms, input first after a resume) probes every connector;
  heads.rs gives, in connector order: Add (connected, not driven), Reconnect (a dark
  head's display back), Changed (driven and connected, but its mode is no longer listed
  or its size differs: Settings is told the new list; the mode in use stays until a
  reconnect, as before M3), then Remove (gone while another head is lit) and Disconnect
  (gone and no other head lit: today's rule, rendering stops, windows stay).
- Add: a free CRTC (a lit head keeps its own), the kept mode or the M9 candidates (each
  also in a combined test with the lit heads), a compositor and an output; the
  connector is marked a real display first, so its kept scale and orientation apply as
  its monitor comes. A blanked screen or paused session starts the head blanked or
  paused. No CRTC or no mode: logged, left dark (tried again at the next re-check).
- Remove: the output is removed (`output::remove`: the monitor's workspaces move to the
  primary, or to the next monitor when the primary went; its layer surfaces are closed;
  the global is disabled, destroyed 5 s later), the head dropped and its CRTC cleared.
- The state side (monitors.rs, windows.rs, layout/workspaces.rs): a monitor removed
  appends its used workspaces whole, in order and tagged with where they came from,
  before the receiving monitor's empty one; a drag or switcher in progress is ended; the
  lock keeps every bit of the remaining monitors. A monitor added is inserted by its
  connector order (so a returning HDMI-A-1 is the primary again), and the workspaces
  tagged for its connector that still exist come back in their old order, the one it
  showed shown again. A workspace emptied in the meantime loses its tag. Settings is
  told the outputs again. Nothing is kept across logins.
- The login screen (sash-greeter): the screen on the primary output, a background
  surface with the built-in wallpaper on every other output; when its display goes, the
  screen is made again where sash-wm puts it (at most 8 times, then it exits as before).

### Tests

- `backend/drm/heads.rs` (6): connector order on the owner's card (HDMI-A-1, 774,
  before DP-1, 779), CRTC assignment, a refused combined commit dropping the newer
  head to its next mode, one head as the M9 validation, the re-check actions, the last
  display kept dark. `backend/drm/mode.rs`: the per-connector fault injection.
- `tests/hotplug.rs` (6): unplugging and replugging moves workspaces away and back; a
  workspace moved away stays; unplugging the primary; a locked and a pending lock
  through hotplug; the removed output's global.
- `tests/monitor_settings.rs` (3): every display's keys and one trial over two
  displays (refusals, revert, keep, the file's lines, unplug and replug); the state
  file's per-connector lines; the migration and a returning display's kept values.
- sash-shell `greeter::tests::other_displays_show_the_wallpaper_and_the_screen_comes_back`.

### Known limits

- Not verified on hardware (docs/multi-monitor-hardware.md). Combined TEST_ONLY
  commits are built by hand with the drm crate (Smithay tests one CRTC at a time); their
  behaviour on NVIDIA is unknown.
- Screen capture (ext-image-copy-capture output sources) still serves the primary only.
- Only one GPU; a display on another GPU is not driven.
- Changed modes while a display stays connected are only shown, not applied, until a
  reconnect (as before M3).
- Settings > Displays shows the primary only until M4 (built: "Multi-monitor M4, as
  built").

## Multi-monitor M4, as built (2026-12-20)

docs/multi-monitor-plan.md section 5, M4.1 and M4.2; M4.3 (the dock menu's "Move to
display N") was built after the owner approved it (2026-12-20, below); the dock's
workspace chips per monitor were built in M1.8b.
Built and tested headless only (nothing on a real display, no DRM).

### sash-wm (M4.1)

- Keys, per display (sent; `.position`, `.default_mode` and `.dock_position` also set by
  Settings): `monitor.<connector>.position` ("x,y", global logical pixels),
  `.logical` ("WxH", sent only), `.default_mode` (tiled, floating) and
  `.dock_position` (bottom, left, right); `monitors.primary` (a connected connector).
  The plain `monitor.*` keys (the primary's alias since M2.4) are gone from the
  protocol: `monitor.try`, `monitor.scale`, `monitor.transform` and the sent plain keys
  are unknown keys now. The state file keeps its plain lines for the primary (the
  migration and a primary that is not a real display read them).
- The arrangement: monitors::normalize_arrangement places the displays in index order,
  the one just moved last; each takes its wanted place when it overlaps none placed and
  touches one (the first always); one that cannot waits, and when nothing more can be
  placed the first waiting goes to the nearest place flush against a placed display's
  side (sliding along it towards where it was wanted, edges aligned where possible).
  The result is shifted so the top left of them all is 0,0. A move freezes every
  display's place at what it is, then normalises; a display plugged in takes its kept
  place (or the right of the others). Positions are numbers of at most 6 digits, at
  most 16 x 16384 from 0. A place is applied at once, with no trial (nothing can go
  dark; moving it back undoes it), saved per connector for real displays only, and
  sent back for every display (sash-wm's normalised places win). Outputs move in the
  space, the pointer stays on its output, layouts are re-arranged.
- The primary: `monitors.primary` chooses it (refused for a display that is not
  connected); saved for real displays, applied when that display is connected. The old
  sash_shell_v1 events and requests, the shell's primary flag (sash_shell_output_v1),
  old screenshot requests and the windows of a monitor that goes away follow it. The
  numbers stay by connector order.
- Per display: `default_mode` is the mode new workspaces on that display start in;
  `dock_position` its dock's side, refused (invalid value) when another display touches
  that side. A side that a later move makes shared is shown on the first free side of
  bottom, left, right (bottom when none is free) without changing the choice. The
  Desktop page's global `default_mode` and `dock_position` set every display and clear
  the per-display choices (kept and saved). Saved per connector for real displays.
- The dock side for sash-wm's own drawing (towards the dock, autohide) is per monitor
  (`dock_side`). The OSD and the switchers still use the primary's side (known limit).

### The shell

- Each dock takes its monitor's side (`monitor.<connector>.dock_position`, else
  `dock_position`); a dock whose side changes is made again on its new edge, the others
  stay. The main wallpaper (with the desktop items) moves to the primary; the others get
  the extra wallpapers.
- Fixed: a dock made for a monitor after start (another primary gives the old one a
  new dock) was created at width 0, a layer-shell protocol error that cut the shell's
  connection; it is created at its size.

### Settings > Displays (M4.2)

- Every row reads and sets the shown display's own keys (`monitor.<connector>.*`, the
  new Target::SetDisplay). With one display the page is as it was: its five goldens are
  unchanged.
- With two or more: the arrangement card draws each display at its place and logical
  size, scaled together to fit (docs/design.md "Displays, several", PROPOSAL); a click
  or Tab and Enter selects one, and the section below follows it ("Display N", its
  inches and connector). A drag (after 4 px) moves it, snapped flush against a
  neighbour's side with its edges caught within 13 px of the drawing, drawn where it
  would go, and sent once at the release; leaving the window cancels it. The arrow keys
  on the focused display move it 34 px of the drawing, then to the nearest flush place
  that way. Main display, Dock position (only free sides; the detail names the shared
  ones) and Default layout are rows of the selected display; Identify is for all.
- Tests: sash-settings/tests/displays.rs (10: goldens of two and three displays, dark
  and light, one at 1.5, one at 640 x 400; rows and their keys; drag; arrow keys; main
  display; tab order; window sizes 400 x 300 to 2560 x 400 with every control reachable
  and shown), sash-wm/src/tests/arrangement.rs (6: a proptest of 512 random
  arrangements, kept places, the keys with refusals, saving and replugging, per-display
  layout and dock side, the primary flag, and the real shell's tray and dock side).

### Known limits

- The dock side picker leaves shared sides out of its list (menus have no disabled
  rows); the plan said "greyed out".
- An arrangement change is not on the trial (decided here, for the owner).

### Follow-ups (owner, 2026-12-20), as built

- Unselected displays in the arrangement: the page surface inside a 1 px ring of the
  tertiary token (was the pressed overlay and the hairline, 1.17:1 and 1.21:1 against
  the light card; 1.27:1 and 1.15:1 dark). The ring against the card: 5.61:1 light
  (#5A636A on #F3F5F7), 4.07:1 dark (#838688 on #22282C); a unit test keeps it at 3:1 or
  more in both appearances. Six goldens re-blessed (two and three displays).
- Move to display N (M4.3): the dock app menu's single-window rows (app tile with one
  window, a window's own tile), after Move to workspace, one per display but the
  window's own (Shell::other_displays: two or more outputs, numbered and with their
  workspaces told), by number. No protocol change: the row sends
  sash_shell_output_v1.move_to_workspace on that display's object with its shown
  workspace. sash-wm's cross-monitor move there now shifts a floating window by the
  usable areas' offset (as mod+Shift+arrows, M1.4) instead of keeping its global place
  (which left it on the monitor it came from, held only by the visibility rule); a
  tile goes in by the insertion rule with no point (the focused tile there). The menu's
  "Move to workspace N" on another dock gets the same fix. Minimized windows stay
  minimized, a fullscreen one stays fullscreen there (it replaces that monitor's), a
  dialog goes with its parent's family (what the workspace rows did; mod+Shift+arrows
  still refuses those three). Tests: menu unit tests, a golden
  (dock-menu-displays-{dark,light}-x1), multi_monitor
  `move_to_display_sends_a_window_to_another_monitors_shown_workspace` (three outputs),
  shell_monitors `the_dock_menu_moves_a_window_to_the_other_display` (the real shell:
  rows, keyboard choice, the move, then display 1 offered).
- The dock over fullscreen while the launcher is open: while the launcher (the shell's
  layer surface with a dismiss grab) is mapped on a monitor showing a fullscreen
  window, that monitor's dock (the shell's top-layer "dock") is drawn above the
  fullscreen window with its blur, below the overlay layer, and hit-tested there
  (`Sash::dock_lifted`, render.rs, layer_above). Nothing is laid out again, fullscreen
  stays, no zone changes; other monitors unchanged; never while locked. With
  `dock.autohide` the launcher already holds its dock shown. Tests: launcher_dock.rs
  (two monitors with a fullscreen window each; hit-testing and the lifted flag; the
  harness draws nothing, so the drawing order itself is checked only by reading).
- A press on the dock while the launcher is open goes through: sash-wm's dismiss grab
  lets a press on the shell's dock reach it (the grab stays; protocol text updated, no
  version change); the shell closes the launcher on that press and the release does
  what the dock does (calendar, quick settings, tray, chips, tiles); the launcher's own
  tile only closes it (the click that closed it does not reopen it). A press elsewhere
  still only closes it. Tests: launcher_dock.rs (clock, status area, an app tile, the
  launcher tile, a press elsewhere).

## Accessibility A1, as built (2026-12-20)

docs/accessibility-investigation.md, step A1 (the owner's nine answers as recommended):
Settings and the launcher are read and operated over AT-SPI. A2 (the key path, starting
Orca, the setting, the keybind) is not started, so Orca's own commands (Insert+...) do not
reach it yet; Tab, the arrows, Enter and Space do, and Orca speaks what they focus.

- Crates: `accesskit` =0.25.2 and `accesskit_unix` =0.24.2 (default features off,
  `async-io`) in sash-ui on the pinned zbus =5.19.0. Cargo.lock gained exactly the 17
  approved crates and changed no other version: accesskit 0.25.2, accesskit_atspi_common
  0.21.2, accesskit_consumer 0.39.3, accesskit_unix 0.24.2, atspi 0.29.0, atspi-common
  0.13.0, atspi-proxies 0.13.0, foldhash 0.2.0, futures-macro 0.3.34, phf 0.14.0,
  phf_generator 0.14.0, phf_macros 0.14.0, phf_shared 0.14.0, static_assertions 1.1.0,
  zbus-lockstep 0.5.2, zbus-lockstep-macros 0.5.2, zbus_xml 5.2.1. cargo deny: ok.
  Dev-dependencies only (already in the tree): zbus in sash-ui, atspi-common in sash-ui,
  sash-settings and sash-shell (the tests read AT-SPI roles and states).
- sash-ui/src/a11y.rs: `Bridge`, one AccessKit adapter per window or layer surface the app
  exposes (`App::accessible` / `App::accessible_mut`, default none); popups of that surface
  are subtrees of its tree. The adapter's handlers only post a `Message` to a calloop
  channel (sash-ui's `Ui` is not `Send`); `request_initial_tree` returns none, and the main
  loop builds the tree and sends it with `update_if_active` (the closure runs only while a
  screen reader listens: nothing is built otherwise). After the first full tree only the
  nodes that differ are sent.
- When trees are sent (sash-ui/src/app/access.rs): after an exposed surface (or one of its
  popups) is drawn, on activation, after an action, on a keyboard enter or leave. The
  window's focused state follows wl_keyboard.
- Stable ids: each node's id is a hash of its parent's id, its role, its name and its
  place among siblings with the same role and name, never the widget's slot, so a page
  Settings builds again keeps every object (tested).
- The mapping: an access role on `Node` (`AccessRole`: heading levels, list and list item,
  combo box, check box, radio group and button, menu, menu item and radio menu item,
  dialog, search field), a description, a value text, expanded and selected; without one,
  sash-ui's own roles map (button, toggle as a switch, slider, text field; a masked field
  is a password input; an editable container a multiline input). Unnamed groups are
  flattened; inside a pressable only interactive children are nodes and its labels become
  its description (a dropdown keeps its value label as a child: AT-SPI has no value text
  for a combo box). Sliders carry their value, range and step; text fields carry their
  text as a text run with the caret (or selection) and the placeholder. A password field
  carries one bullet per character, never the text.
- Actions become the keyboard: Focus focuses the widget; Click (DoAction 0) focuses it and
  gives the app Enter (a text field is only focused); Increment and Decrement are Right
  and Left on a slider; SetValue (Value.CurrentValue) is that many arrows (at most 256);
  ScrollIntoView scrolls. Apps need no new code for them.
- sash-ui controls: the dropdown is a combo box with its value, the menu a menu of radio
  items (or plain items for rows that leave), the segmented control a radio group, the
  dialog card a dialog with its message as the description and its title a heading, the
  checkbox a check box, the page title (`add_back_header`) a heading.
- Settings: the window ("Settings", menus and dialogs included, as they are in its tree);
  the page title heading 1, section headers heading 2; the page list a list whose rows are
  items, the shown page selected; switches carry their detail as the description; picker
  rows say whether they are open; the theme cards and accent swatches are radio groups;
  the search field a search field.
- The launcher (only while shown): the search field, the "Pinned" / "All apps" /
  "Results" heading and "Recent files" heading, the app grid and the recent files as
  lists of items (a file's folder and time as its description), the footer's buttons.
  The docks, menus, popovers, the lock screen and the other surfaces are not exposed (A3).
- The adapter exists only in processes whose `main` calls `sash_ui::a11y::enable()`:
  sash-settings and sash-shell. Every other app and every test is unchanged.
- Client text (app names, file names) goes into the accessible tree, as a screen reader
  must read it; sash-text's `ClientText::for_assistive_technology` is its only way out
  there. a11y.rs logs nothing and has no Debug output of text.

Tests (private dbus-daemons only, never the owner's buses; one test per binary because
AccessKit keeps one connection per process): sash-ui/tests/support/atspi.rs is a stand-in
world: a session bus with a stand-in `org.a11y.Bus` (GetAddress, `org.a11y.Status`
IsEnabled off until the reader sets it), an accessibility bus with a stand-in registry
(`Socket.Embed`), and a reader that walks GetChildren, GetRole, Name, Description,
GetState, reads Text and Value, calls DoAction, GrabFocus and sets CurrentValue, and hears
`Event.Object` signals.
- sash-ui/tests/a11y_bus.rs: nothing built, embedded or posted while IsEnabled is off;
  the tree's roles, names, description and states; a slider's value; the password only
  bullets (the secret in no name or description); Tab is heard as a focus event on the
  switch; DoAction flips the switch and the same object reads as pressed and focused
  after the page was built again; setting the slider's value moves it; GrabFocus
  focuses; IsEnabled off stops all building.
- sash-settings/tests/a11y.rs: the Appearance page: the window, "Pages" list with
  Appearance selected, the headings, the search field, the Theme radio group with Dark
  checked, "Glass effect" as a toggle button with its description and pressed state, the
  "Icon theme" combo box with its value inside; Tab heard; DoAction turns the glass off
  (the value changes, the same object is announced unpressed: a `pressed` StateChanged);
  DoAction on the dropdown opens its menu with the chosen radio item checked; Escape
  closes it.
- sash-shell/tests/a11y_launcher.rs: the search field (editable), the headings, the app
  grid and the recent files as lists in reading order, a file's folder in its
  description; typing "bro" shows in the field's text with the caret at 3, the heading
  becomes "Results" and the list holds Browser only; Down focuses the tile and the focus
  is heard; DoAction on it starts the app (`Request::Launch`).
- Unit tests in a11y.rs: roles, states and values; a password is only bullets; ids stay
  when a page is built again; actions become keys.

Measured (release, this machine):
- Binary size, stripped: sash-settings 12 489 936 -> 14 648 056 bytes (+2.06 MiB),
  sash-shell 16 835 040 -> 18 962 168 bytes (+2.03 MiB). (Before: the release build of
  main at 7422f7b's time.)
- With no screen reader: 100 updates of the Settings window cost 0.8 µs in all (the
  closure is never called; no tree built, counted by the test). The cost in every process
  that calls `enable` is AccessKit's thread and its session-bus connection watching
  IsEnabled: in the Settings test process RSS 10 476 -> 11 712 KiB (+1.2 MiB) and threads
  10 -> 11. While a screen reader reads: 12 512 KiB (+0.8 MiB more), still 11 threads.
- A Settings page (Appearance, 72 nodes): the first tree 149 µs, an update with nothing
  changed 66 µs (the tree is built and compared on each draw while a screen reader
  listens).

Known limits: no key path (A2), so Orca's own commands do not work in Sash yet; AccessKit
0.21's AT-SPI side has no expanded state (picker rows and dropdowns set it, AT-SPI does not
carry it) and no value text for a combo box (its value is read from the label inside);
caret movement inside text is not announced as Orca expects (the text and caret are
current, A4 does the rest); only Settings and the launcher are exposed (A3, A4);
positions are window-relative (Wayland gives no global coordinates); the runtime glue
(app/access.rs) is exercised only through the bridge in tests, not over a real Wayland
connection with a bus.

### System monitor memory split (2026-12-20)

- Apps is AnonPages + Shmem from /proc/meminfo (at most what is in use), System the rest
  of what is in use (total less available, less apps). Before, Apps summed every
  process's resident size, which counts shared pages once per process and swallowed the
  whole figure, so System read 0. The per-process list still shows resident sizes.

## A slow client's resize and the dock menu's workspaces, as built (2026-12-20)

- No hole while a slow client catches up (owner asked, 2026-12-20). Before: during a
  resize sash-wm drew the frame (outline, bar, rounded mask, dim) at the new rectangle
  at once and the client's last, smaller buffer at its origin, clipped (M3); the rest
  of the client area had nothing of the window in it, so whatever was behind showed
  through: the wallpaper, the windows below, or the clear colour (the dark page, near
  black). After: a still window whose client geometry is smaller than its rectangle
  (on either axis) gets backing strips in the part its buffer does not reach (a strip
  down the right side, the full height, and one along the bottom up to it; the far
  edges where Smithay draws the buffer, render.rs `uncovered_of`/`uncovered_strips`),
  filled with the theme's page (what Sash's apps fill their windows with; the glass
  tint for a glass window, as its bar), through the window's rounded shape, below its
  surfaces (so under the dim and the outline), cached like the decoration pieces
  (decorations.rs `backing_elements`). Never on a fullscreen window, never while the
  window moves (option A already scales the newest buffer to the drawn rectangle),
  none once the buffer is the rectangle's size (the 2 px stretch, `fill_scale`, covers
  rounding). A client that keeps a buffer smaller than its tile (no wish to fill it)
  now shows the page there instead of the wallpaper. Client pixels are never sampled.
  A client that commits a new-size buffer whose content it has not painted yet (black
  from the app itself) is not something sash-wm can see or fix.
  Tests: render `uncovered_strips_tile_the_rest_of_the_client_area`, decorations
  `a_buffer_behind_its_rectangle_leaves_nothing_uncovered` (scales 1 and 1.5;
  covered: none; fullscreen: none), gpu `gpu_backing_fills_what_a_slow_buffer_leaves`
  (GPU, scales 1 and 1.5, over a magenta clear colour: no magenta inside the shape,
  the strips are the dimmed page, the cut-off corner still the clear colour; frames
  looked at), `gpu_backing_cost` (3440x1440, ten tiles with gaps, release, full
  frames; before = the strips turned off in the source for the run): clients at their
  size p50 327/329 us before, 328/314 us after (no strips: unchanged); all ten clients
  behind (15 strips) p50 295/291 us before, 372/359 us after, p95 under 0.5 ms.
- "Move to workspace N" from another monitor's dock offered every workspace of that
  monitor but the index of the window's own workspace on its own monitor (the filter
  compared the window's index with the dock monitor's workspaces). The rows now leave
  out only the window's current workspace, and only when the window is on the dock's
  monitor (`Shell::workspace_choice`, `menu::Workspaces`). Tests: menu
  `another_monitors_dock_offers_every_workspace`, shell_monitors
  `another_monitors_dock_offers_every_workspace_there` (the real shell, two monitors).

## Accessibility A2, as built (2026-12-20)

docs/accessibility-investigation.md, step A2 (key path option A): Orca's own commands
reach it in Sash. sash-wm starts and stops Orca by a setting and a key; the shell serves
`org.freedesktop.a11y.KeyboardMonitor` (the interface GNOME 48 serves, which Orca 48 and
later use on Wayland) to that one process only; sash-wm decides per key what Orca holds
back.

- The setting `accessibility.screen_reader` (on, off; default off; a new key on the closed
  list, for the owner to confirm): validated, stored and broadcast by sash-wm like the
  others, set only by Settings (the shell may not). sash-wm also sends the read-only
  `accessibility.screen_reader.available` ("yes" when /usr/bin/orca is on the fixed list's
  terms: present and root-owned; "no" otherwise), with every bind and after every change.
- Settings > Accessibility (System group, after Keyboard and mouse; Tabler "eye", the set
  has no accessibility glyph bundled): one section "Seeing" with the Screen reader switch;
  with Orca missing its detail says "Orca is not installed. Install the orca package, then
  turn this on" (the switch stays settable). docs/design.md has the PROPOSAL; no new value.
  Adding the sidebar row moved every full-size golden's sidebar (90 goldens re-blessed;
  each checked to differ only in the sidebar rows below Keyboard and mouse, the shortcut
  count "81 set" on the Keyboard page, and the small windows' scroll position).
- Starting it (sash-wm/src/screen_reader.rs): /usr/bin/orca is a new fixed-list entry
  (`Program::ScreenReader`, absolute, root-owned, never looked up in PATH), started
  unprivileged like the recovery terminal: the dock's clean environment, its own session,
  DISPLAY and WAYLAND_DISPLAY, stdin and stdout to /dev/null; never the debug program
  directory override (it reads only the fixed list). Only when sash-wm runs the session
  (the DRM backend) and never in greeter mode: nested, Orca would join the host desktop's
  buses. At login it starts once the shell has bound sash_shell_v1 (the shell serves its
  keys). sash-wm keeps a pidfd of it (pidfd_open by raw syscall; no crate) and a reaper
  thread reports its exit to the main loop.
- Stopping: turned off, SIGTERM through the pidfd, SIGKILL after STOP_GRACE (3 s) if it is
  still there; never a signal by pid or by name.
- Restarting (constants, proposed): an exit while wanted restarts it after 0.5, 1, 2, then
  4 s (RESTART_DELAYS); at most 5 starts in 60 s (MAX_STARTS, WINDOW), then it is left off
  with an error in the log until the setting is turned on again (Settings, or the key
  twice). Each start, stop, exit and the give-up are logged (pid only) and recorded.
- The key: Super+Alt+S toggles the setting (saved and sent to Settings, as Settings would);
  mod+Ctrl+S does the same where Super is the host's (nested runs; Super+Ctrl+S on a real
  session). Both are global, come before the screen reader's grabs, work while locked
  (the only keybind besides the VT switch that does) and never reach a client. Clash test:
  `super_alt_s_toggles_the_screen_reader` and the table's duplicate check.
- The pidfd to the shell: sash_shell_v1 version 23 (protocols/sash-shell-v1.xml):
  events `screen_reader_process(fd pidfd)` (sent at bind and at each start to shells of
  version 23) and `screen_reader_ended`; request `set_screen_reader_keys(uint watch, uint
  grab_all, array modifiers, array keystrokes)` (native-endian u32 words: keysyms;
  keysym-and-mask pairs; at most 16 and 256 kept; an array whose length is not a multiple
  of its word size is ignored whole; ignored while no screen reader runs); event
  `screen_reader_key(uint released, uint state, uint keysym, uint unichar, uint keycode)`,
  sent only to the shell object whose mirror is in force.
- The shell (sash-shell/src/keyboard_monitor.rs, zbus on its own thread, no new crate):
  name `org.freedesktop.a11y.Manager` at `/org/freedesktop/a11y/Manager`, asked for
  without replacing another owner (queued behind it), only when sash-wm runs the session
  (SASH_OWN_SESSION=1, main.rs); WatchKeyboard, UnwatchKeyboard, GrabKeyboard,
  UngrabKeyboard, SetKeyGrabs(au, a(uu)) and the KeyEvent signal (b released, u state,
  u keysym, u unichar, q keycode), sent to each verified caller, never broadcast.
  Verification: the caller's `GetConnectionCredentials` `ProcessFD` and sash-wm's pidfd
  must name the same live pid (/proc/self/fdinfo "Pid:"); a reader that changed or died
  since voids it. Anyone else, or a bus that gives no ProcessFD, gets AccessDenied and no
  signal. At most 8 verified connections; more than 16 modifiers or 256 keystrokes in one
  call is InvalidArgs. The callers' requests are merged and mirrored to sash-wm; a caller
  leaving the bus (NameOwnerChanged), the reader ending or the shell going drops them.
- The key order in sash-wm (seat.rs): the wake key, the VT switch, then quit, the
  recovery keys and the toggle (never held back), then the screen reader's grabs, then
  Sash's keybinds, the switchers and the client. Held back: every key under grab-all; a
  grabbed keystroke (its keysym, with the mask less Caps Lock and Num Lock); a grabbed
  modifier pressed alone (Insert, Caps Lock), and every key while it is down; the same
  modifier pressed again within the key repeat delay passes (its own meaning). A key whose
  press was held back has its release held back. Every key is sent while anything is
  asked for, at most 200 a second (MAX_KEYS_PER_SECOND; the rest dropped and counted).
- Typed characters (decision, for the owner): while the session is locked, and while a
  first-party password field has the keyboard, keys that type (a non-control character)
  are never sent and never match a keystroke grab; keys that type nothing (modifiers,
  arrows, Tab, Enter, Escape) still are, so Orca can still be driven. A password field is
  known through sash_settings_v1 version 2 `set_secure_input(uint on)`: sash-ui sends it
  by itself while the keyboard's surface, as the app exposes it to AT-SPI (Settings'
  window and the launcher, A1), has a focused masked text field, and the shell's polkit
  prompt sends it while
  shown (Ctl::set_secure_input); sash-wm honours it only while the keyboard is on that
  client's surface and forgets it when the client's last settings object goes. The lock
  screen needs none (the lock covers it). Greeter mode starts no screen reader.
- Privacy: no key, keysym, character, grab set or bus name is logged or recorded; the
  debug log has counts only (watch, grab-all, how many grabs). ReaderKey and ReaderKeys in
  sash-ui show nothing or counts only in Debug.

Tests (real output in the A2 report):
- sash-wm/src/tests/screen_reader.rs (the harness, stand-in program /bin/sleep through the
  same spawn path, /bin/true for the cap; the real Orca never runs): off by default; on
  starts it and the shell's pidfd names its pid; off stops it and the shell is told; a
  killed reader is restarted, one that keeps exiting is given up on, turning it on again
  starts it; Super+Alt+S toggles (Settings hears on and available yes; the key reaches no
  client), also while locked, both ways; a mirror before any reader is ignored; watch
  sends press and release and delivers them; Ctrl+H grabbed is held back from the client
  while Ctrl is delivered, and every key is sent in order; Insert held back with Alt+C
  under it (no window closed); Insert twice passes; grab-all keeps Alt+C from Sash's
  keybind but Super+Alt+S still toggles; another shell object hears nothing; with the
  reader gone Alt+C closes again; a password field (set_secure_input) and the lock keep
  letters from the reader (Tab and Shift still sent, the field still gets its letters);
  the caps (16 and 256 kept, bad lengths ignored, 200 a second); no /usr/bin/orca: Settings
  is told "no" and nothing starts. Unit tests in screen_reader.rs for the decisions, the
  backoff and the caps; keybinds, programs and settings tests for the new rows.
- sash-shell/src/keyboard_monitor.rs (a private dbus-daemon; the "screen reader" is the
  test process, whose pidfd sash-wm would have sent): the verified caller's watch, grabs
  and grab-all are mirrored, KeyEvent arrives in order, too many grabs are refused, unwatch
  and leaving the bus take them back; another process's caller gets AccessDenied for every
  method and no signal, before and after a reader exists, and after the reader ends; a dead
  pidfd and a non-pidfd name no pid.
- sash-settings/tests/look.rs `the_accessibility_page`: goldens dark, light and Orca
  missing (looked at), the switch named "Screen reader" and reached by Tab, a press sends
  on then off, the missing detail; the shortcut list counts the two new rows.
- sash-ui: `a_focused_masked_field_is_a_password`.

Known limits: Caps Lock as Orca's modifier still toggles the keyboard's Caps Lock state
(Smithay updates the state before the filter sees the key; the key itself is held back);
whether the owner's dbus-broker gives `ProcessFD` is to be checked on the machine (without
it the shell refuses every caller: nothing breaks, Orca's commands just do not work);
whether Orca re-registers its grabs after the shell restarts is to be heard on hardware;
the rate cap may drop a release when more than 200 keys a second arrive; password fields
on surfaces not exposed to AT-SPI (quick settings' Wi-Fi password, other apps' fields) are
not known to sash-wm, so their letters reach Orca (A3 exposes more surfaces); X11 apps' keys
reach Orca the same way (they pass the same filter). Not verified with the real Orca.

## Optimisation pass (2026-12-20)

The owner measured sash-wm at 479 MB RSS with glass on and 201 MB with it off, and
sash-shell at 71 MB and 21 MB. What was found, fixed and measured:

### Where the blur memory goes

- Textures are not process memory on the owner's NVIDIA driver (620): four 5120x1440
  textures (118 MB) raised a test process's RSS by 5.7 MB, all of it at the first
  (driver set-up). The blur's scratch (29 MB at 5120x1440) and levels live in VRAM.
- The two largest parts of the "glass on" breakdown are file-backed library pages:
  libLLVM (82 MB, Mesa's, loaded by glvnd's Mesa vendor library even on NVIDIA) and
  libnvidia-gpucomp (62 MB, NVIDIA's shader compiler). They are shared and reclaimable;
  in the owner's running sash-wm (glass off, 1 h 23 min) both were mapped with 0 kB
  resident. In a test process libLLVM was 43 MB resident right after the EGL context,
  before any blur. Not blur memory, and not something sash-wm can free; keeping Mesa
  out of the process (an EGL vendor setting) is a question for the owner.
- What blur does cost in RSS is driver bookkeeping per texture made: 500 animated
  frames of a glass window changing size grew /dev/nvidiactl by 4 MB before and 2 MB
  after this pass (it plateaus).
- The client shared memory (memfd:smithay-client-toolkit, 31 to 47 MB in sash-wm) is
  the shell's and the apps' buffers, mapped by sash-wm; the shell's pool never shrank
  (below).

### Fixed

- blur.rs: level textures in 64 px buckets, drawn into again while they hold the new
  sizes (the taps are clamped to the used part, so edges extend as with exact sizes):
  40 frames of a glass window growing 3 x 2 px a frame made 21 textures, was 280. The
  clamp also stops the down pass from reading outside the area: the edges of a blur no
  longer darken from what lay outside (up to 20 levels different at the far edges of
  the test scene; the middle is unchanged; sigma tests unchanged).
- blur.rs: blurs kept per surface and output. Drawing an output with no glass let go of
  the other output's blurs, which were then drawn again on every frame of their own
  output (with two outputs, every frame); a picture of one window let go of the
  output's blurs too. One scratch for every output (grown to the largest), freed with
  the last blur.
- sash-ui: each surface has its own shared-memory pool, made for its size and dropped
  with it. One pool for the whole process only ever grew, so a full-screen launcher,
  lock screen or screenshot tool kept its buffers (up to 3 x 29 MB at 5120x1440)
  resident in the shell, and mapped in sash-wm, after it closed. A panel drawn at
  scale 2 then 1 now holds 277 kB (was its largest, 1.1 MB, for good).
- sash-wm: a title change of a window that shows no title (tiled, own decorations,
  hidden workspace) asked for a frame every time; now at most 20 a second per window
  (10 000 titles a second: 22 frames in 1.2 s, was a frame per presented frame).
- sash-wm: the launcher's closing picture (GPU textures of every launcher surface) is
  let go once it has faded, not when the launcher opens again.
- sash-wm: a KDE decoration mode for a surface destroyed before it became a toplevel is
  forgotten with it (it was kept for good).
- sash-wm: keys and buttons whose release was to be swallowed are forgotten when the
  session comes back from a VT switch (the next press of that key looked held to the
  app; a kept button turned focus follows cursor off).
- sash-wm: a layer surface's centred offset no longer overflows on extreme margins
  (a panic in debug builds).
- sash-wm: X11 configure requests, size hints and drags use the window's own layout,
  not the focused monitor's (an X11 window on another monitor could not resize itself
  and lost its hint changes).
- sash-shell: one lock-screen media tick chain (each media change started another that
  ticked every second until playback stopped) and one idle timer (one per key before).
- sash-shell: launches and desktop opens waiting for their token keep the app's id: a
  rescan in between launched another app, or panicked on a shorter list.
- sash-shell: a wallpaper configure at an unchanged size no longer decodes the picture
  again on the main loop.

### Flaky tests

- The X11 paste tests waited for the keyboard, not for the bridge to own the X
  selection: a paste sent in between went to the test's own window and no
  SelectionNotify came (1 in 6 runs failed; 0 in 8 after).
- The silent-client test treated one roundtrip as proof that a pong was read; a second
  roundtrip, sent after the pong, waits for it.
- priority_of_a_child judges from the child's own nice (under nice 19 Low is a raise).
- Test servers take their own socket names (sash-test-<pid>-<n>), so test runs side by
  side never run out of the 32 wayland-N names; the harness removes its Wayland socket,
  lock and synthetic input socket (the listening source is never dropped: sources that
  hold a loop handle keep the loop alive); debug sash-wm removes its input socket at
  exit.
- The harness's and the shell tests' failure deadlines are 20 s (were 5 s): a debug
  shell starting, drawing and encoding under other builds took longer.

### Follow-ups, done (owner approved, 2026-12-20)

- Window list titles: at most 20 title or app id updates a second per window reach the
  shell (`window_list::STRINGS_PER_SECOND`, as the bars' shapings); the rest are
  coalesced and a timer brings the last one. 10 000 titles a second from one client:
  the shell heard 21 in 1.0 s and the final title (`title_spam_reaches_the_shell_rate_limited`).
- Explicit sync: at most 16 commits per surface wait for their buffer
  (`syncobj::WAITS`; acquire points and implicit dmabuf fences alike). The protocol lets
  the compositor neither sample a buffer before its acquire point nor drop a commit, and
  names no error for too many waits, so the commit beyond the cap is cancelled and the
  client is disconnected with wl_display.error.no_memory (as for too many binds), logged
  at warn. A destroyed surface's waits are unregistered (a client that went away left
  its sources in the loop for good). Test: a pipe nobody writes to stands in for a fence
  that never signals (`commits_waiting_for_their_buffers_are_capped`).
- The shell decodes the wallpaper on a worker thread ("wallpaper") when the picture or
  its size changes; the picture shown stays until the new one is ready (at a new size
  the stand-in shows meanwhile, as other monitors already did); a newer request
  supersedes an older one, and a file that did not load is not tried again for the same
  size. A 4000 x 3000 PNG decoding: the slowest dispatch 5 ms
  (`the_wallpaper_decodes_off_the_main_loop`). Wake tag 45 was used twice (drives and
  the screen reader's keys); drives now 46.
- sash-shell forgets an output's size, workspaces, layout and its windows' places when
  the output goes (`the_shell_forgets_a_removed_output`); states and workspaces of
  windows not known yet are capped at 4096 (`EARLY_WINDOWS`).
- The launcher's Recent: every bookmark is read (the file stays capped at 4 MiB) and
  the newest 4096 are kept wherever they are; the end tag is looked for only up to the
  next bookmark, so a file of unclosed start tags is read in linear time.
- The volume and brightness indicator arms one timer, re-armed, instead of one per key
  (`volume_keys_keep_one_indicator_timer`).

### RAM pass (owner, 2026-12-20: "save on RAM as long as nothing works or looks different")

Measured on the owner's session before it: sash-shell 120 MB RSS (its wallpaper layer's
pool 38.7 MB, two full buffers; the decoded wallpaper 19.4 MB; heap 21 MB; 54 threads),
sash-wm 153 MB (21 MB of it the shell's wallpaper buffer, mapped to read it).

- Built: a sash-ui surface that has not drawn for 5 s (`TRIM_AFTER`) gives back the pages
  of its buffers the compositor does not hold, but the one it showed last (madvise
  MADV_REMOVE on the shared memory: the pages leave both processes' memory), and marks
  each whole to be drawn when it is next used; then malloc_trim(0) returns what malloc
  holds free. One timer, re-armed only while something draws (idle stays 0 frames).
  Every Sash app and the shell. Test `idle_buffers_are_given_back_and_drawn_whole_again`:
  a 512 x 101 panel resident 417 792 bytes, 206 848 given back, 212 992 after; each
  partial redraw afterwards equals a whole draw byte for byte (it fails without the
  whole redraw). Expected on the owner's session: about 19 MB off the shell (one of the
  wallpaper's two buffers) and the same pages off sash-wm's count, plus each idle app's
  and panel's second buffer; malloc_trim's share is not measured.
  Cost: the first change after 5 s idle redraws that buffer whole (once).
- Not done, and why:
  - Dropping the decoded wallpaper: the wallpaper surface (its next whole draw), other
    monitors and the lock screen draw from it; re-decoding on demand would show the
    stand-in until it is ready, which looks different.
  - Lower cache caps (icons 8 MiB, glyphs 4 MiB): they bound memory already; lower caps
    cost CPU on redraws and were not measured to help.
  - Thread stacks: idle threads hold a few pages each; not worth a change.
  - Fallback fonts: loaded lazily already, but a character missing from Manrope and Noto
    Sans walks the list and keeps Noto Sans CJK (~20 MB) or Noto Color Emoji (~10 MB) in
    memory for good. Mapping the files instead of reading them would share them between
    all apps and keep only the pages used, but "fonts are read into memory, never
    memory-mapped" is an owner rule (after M14): open, for the owner.

### Open, for the owner

- Mesa in sash-wm's process on NVIDIA (above).

## Shared fallback fonts (owner, 2026-12-20)

- The owner approved sharing the fallback fonts as long as nothing looks or works
  differently. sash-text maps a fallback font file read-only (mmap, MAP_PRIVATE, declared
  through `extern "C"` as sash-ui does for madvise: no new dependency) when it is owned by
  root and not writable by group or others; the pages are the page cache's, shared by every
  Sash process that loaded the same font, instead of a private copy each (Noto Sans CJK
  ~20 MB, Noto Color Emoji ~10 MB per process before). Any other file is read into memory
  as before. The bytes swash sees are the same, so shaping and drawing are unchanged (the
  golden tests run against them).
- Known limit: a font file truncated in place while mapped would fault the process.
  Package managers replace files by writing a new file and renaming it, so a mapping keeps
  the old inode; only root can write these files at all.

## Xwayland on demand (owner, 2026-12-20), as built

Why: the owner's session keeps an idle Xwayland of ~100 MB resident (measured: 102 268 kB
after 46 minutes, NVIDIA, no X11 app running). It never ended by itself: Smithay starts it
with `-terminate`, but Xwayland's terminate check (dix/dispatch.c, `CloseDownClient` and
`ShouldDisconnectRemainingClients`; xfixes/disconnect.c) counts every client that has not
asked to be ignored with XFixes SetClientDisconnectMode, and Smithay 0.7's window manager
connection never asks (wlroots' does). So Xwayland stayed up from login to logout.

What Smithay 0.7 allows: `XWayland::spawn` always grabs the lock, removes the socket file,
binds a new socket, and starts "Xwayland" from PATH with fixed arguments (no extra
`-listenfd`, no terminate delay); `X11Wm::start_wm` needs a client carrying
`XWaylandClientData`, whose fields are private, so only `XWayland::spawn` can make that
client. Starting Xwayland with our own Command was therefore not possible without
patching Smithay (we stay on the crates.io 0.7.0 release).

As built:
- At login (`start_xwayland`, never in greeter mode) sash-wm takes the display itself
  (sash-wm/src/xwayland_display.rs): the lock `/tmp/.X<n>-lock` (our pid, as X servers
  write it; a stale lock of a dead process is taken over) and a listening socket at
  `/tmp/.X11-unix/X<n>` (socket files only, as before). DISPLAY goes out as before.
  Xwayland does not start.
- The listening socket is watched on calloop for readability (nothing is accepted). The
  first X11 app's connection waits in its queue and starts Xwayland.
- Smithay's `XWayland::spawn` is still used, with PATH set to a root-owned folder holding a
  small shim, `/usr/lib/sash/xwayland/Xwayland` (data/xwayland/Xwayland, installed by
  tools/install-sash.sh, checked like the fixed program list). The shim execs
  /usr/bin/Xwayland with Smithay's arguments plus `-listenfd <our socket>` (passed as a
  copy without close-on-exec, its number in SASH_XWAYLAND_LISTENFD, which the shim checks
  and removes); PATH=/usr/bin for Xwayland as before. Xwayland accepts the waiting app
  itself: no connection is refused, lost or proxied.
- Smithay's own socket and lock: around the spawn (and around dropping Smithay's instance,
  which removes the display's files) our socket's file is renamed aside
  (`/tmp/.X11-unix/.X<n>-sash`) and renamed back over whatever Smithay made, and the lock
  is retaken when Smithay's is gone. So the name always leads to our socket; Smithay's
  new socket is nameless after the spawn (Xwayland listens on it too, harmless). A mutex
  keeps these moves apart from other harnesses in one test process.
- Idle end: while Xwayland is ready, sash-wm counts the X11 apps every 5 s (at most a
  quarter of the delay): the connected sockets at the display's address in /proc/net/unix
  (Xwayland's end of each accepted connection carries the listening socket's address;
  apps' ends and the window manager's socket pair have none). No app for 30 s (IDLE_DELAY;
  proposed: closing and reopening an app, or a helper run after another, does not pay for
  a new start): Smithay's instance is dropped (its Wayland connection killed, then
  cleaned up at once in `Server::flush`: the backend otherwise closes a killed connection
  only at some other client's request, and Xwayland would never notice), Xwayland exits,
  and the display waits again: the same number, DISPLAY unchanged. An idle end is not a
  failure. A count that cannot be read keeps Xwayland running.
- Failures as before (an exit within 5 s of ready, a start error), now also an Xwayland
  that dies before it is ready: Smithay reports that only on a read error and otherwise
  polls the closed ready pipe for ever (100% CPU, never reported; measured in a test before
  the fix), so sash-wm watches a copy of the pipe and, when Xwayland's Wayland connection
  is gone before ready, turns Smithay's source off and counts a failure. After a failure's
  delay (0.5, 1, 2, 4 s) the display is watched again (an app still waiting starts the next
  try at once). The sixth failure within 60 s gives up: the watch stops and the display's
  socket and files go, so apps are refused at once rather than left waiting.
- Without the shim (not installed), Xwayland starts at login and is restarted 0.5 s after
  an exit, as before (logged).
- A restart bug found by the new tests (also there before, on every crash restart):
  Smithay's `XWaylandShellState` keeps each surface it paired by serial for ever, while
  every Xwayland counts serials from 1 again, so under load a window of a new Xwayland was
  paired with a dead surface of the old one and never showed. Each new Xwayland now gets a
  fresh state (a new xwayland_shell_v1 global; the old one is removed).
- A server let go can linger (found by check-all, 2026-12-20: `xwayland_starts_again_after_it_exits`
  failed once with ECONNRESET). When sash-wm lets an Xwayland go (its window manager
  connection ended, it crashed, or the idle end), that process can live on for a moment,
  or for good if it hangs, and it still holds the listening socket it was given: it
  accepted the next app from the shared queue and died with it. Now, before Smithay's
  instance is dropped, a fresh socket is bound as `/tmp/.X11-unix/.X<n>-sash-new` and
  renamed over `X<n>` (atomic: an app finds one socket or the other, never none) and
  sash-wm closes its copy of the old one; the old server keeps only a socket nobody can
  reach. Not after a failed start (that server accepted nothing; the app still queued goes
  to the retry). The idle end no longer waits for the old server to report its end: sash-wm
  forgets that window manager at once (its later events, and its disconnect, are ignored by
  id; its X connection is shut down) and waits again, so a hung Xwayland cannot keep the
  display from being served.
- Unchanged and covered by the tests on restarts: the X11 clipboard bridge and the keeper
  (copy and paste both ways after an idle restart), the `sash-x11-focus` seat (made once,
  kept), X11 dialog parents in the file chooser, `_NET_STARTUP_ID` tokens, unmanaged
  windows, scale 1 only.

Tests (real Xwayland, skipped visibly without it): `xwayland_starts_with_the_first_x11_app`
(only the lock and socket before; nothing runs; the first client served and mapped),
`xwayland_ends_when_idle_and_starts_again` (2 s test delay; stays while an app is connected;
ends after the delay, not a failure, same DISPLAY and socket, the process gone; a second app
starts it again), `x11_copy_and_paste_after_an_idle_restart`,
`xwayland_starts_again_after_it_exits` (a crash: not restarted by itself; the next app
starts it; a killed window manager connection ends that server),
`xwayland_failures_stop_the_display` (killed at ready six times: gives up, the socket gone,
an app refused at once), `xwayland_dying_while_starting_is_a_failure` (no busy loop while
retrying; the queued app refused after giving up),
`an_old_xwayland_still_alive_takes_no_app_after_the_idle_end` and
`an_old_xwayland_still_alive_takes_no_app_after_it_was_let_go` (the old Xwayland stopped
with SIGSTOP before sash-wm lets it go: the display waits on a socket the old process does
not hold, the next app is served by a new Xwayland and keeps its connection when the old
one wakes and dies; before the fix the first never waited again and the second found the
old process holding the socket); unit tests of the hand-over, the renewal and the socket
count.

Measured (headless harness, no GPU, so not the NVIDIA numbers): first X11 connect to its
setup reply 45 to 51 ms, Xwayland started on demand; Xwayland resident 250 MB there with
one app (llvmpipe-free shm path; the number to compare is the owner's 102 MB idle with
GL). With no X11 app sash-wm now runs no Xwayland at all.

Known limits: an app that connects in the instant between the last count and the socket's
renewal waits on the old socket and loses its connection (sub-millisecond window, at most
once per idle end); the first X11 app pays Xwayland's start (with GL on NVIDIA likely a
few hundred ms, not measured); the shim must be installed (tools/install-sash.sh) for the
saving.
- tools/text-goldens.sh had been failing silently since sash-wm's tests came to depend on
  the app crates (it copied only four crates into the container); it now copies every
  crate, docs/, data/ and protocols/ and installs the PipeWire headers. Its first real run
  found `titles::bars_with_cjk_and_emoji` out of date (bar-cjk-x1: 33 of 13532 pixels
  differ, worst 216), the same with the old font loading: an earlier bar change, not the
  mapping. Open: re-bless it in the container and look at it.

## Brightness of external monitors: investigation (2026-12-20)

Owner-approved investigation, no code. The report is docs/brightness-investigation.md.
In short:

- **Proposed:** DDC/CI (VCP 0x10) over `/dev/i2c-N`, driven by sash-shell only.
  - One worker thread per bus, with a latest-value slot, flock (shared with ddcutil),
    the spec's 40 ms and 50 ms waits, 3 tries, and a 1 s deadline.
  - Our own codec on nix's ioctl feature: no new crate, and plain read/write rather
    than `I2C_RDWR`, which some NVIDIA builds refuse.
  - sash-wm never touches i2c.
  - Settings goes through a relayed, unstored key `monitor.<connector>.brightness`,
    which follows the `notifications.dnd` precedent.
- **Mapping:**
  - Where the connector has a sysfs `ddc` link (amdgpu, i915, nouveau), use it.
  - On NVIDIA, which has no links (the host's six "NVIDIA i2c adapter" buses hang off
    the GPU), read EDID block 0 at 0x50 on each candidate bus and match it against the
    connector's sysfs `edid`.
  - Identical EDIDs fall back to software dimming. Bus numbers are never stored.
- **Access:**
  - Load `i2c-dev`, and add `uaccess` only for i2c buses whose parent is a display
    controller (`ATTRS{class}=="0x03*"`, ddcutil's own first rule).
  - The `i2c` group, or a rule for every bus, would also open the host's SMBus with
    the DDR5 SPD hubs.
  - What remains open to user processes: the monitor's EDID EEPROM (writable on some
    monitors), every VCP code, and HDCP.
- **Fallback (B3, optional):** the per-head dim factor joins night light in the CRTC
  gamma ramp. k = (p/100)^(1/2.2) is a PROPOSAL. It is not a backlight change: blacks
  stay at the panel's black level and contrast drops.
- **UI:** quick settings' bar acts on the dock's display, and an arrow lists the
  others when several displays can be dimmed. Settings > Displays gets a Brightness
  row (slider 233). The keys move all displays and keep their differences. Writes
  during a drag are at most one per 250 ms (KDE waits half a second to spare monitors'
  NVRAM). The value is read on start, hotplug and panel open, never polled.
- **Steps:** B1 plumbing with the stand-in monitor; B2 UI; B3 gamma.
- **Decisions for the owner:**
  - the udev rule (or the group);
  - the keys `monitor.<connector>.brightness` and `.brightness_via`;
  - relay versus a D-Bus API;
  - keys on all displays or only the active one;
  - whether to build B3, its mapping, and whether its value is kept per connector or
    session-only.

## Icons everywhere (owner, 2026-12-20), as built

The owner reported apps with the generic icon in the launcher, the dock, Settings > Sound
and quick settings while the same app had a real icon elsewhere. The investigation found,
on the owner's machine (27 third-party entries shown in the launcher): 3 entries whose icon
lay only in `~/.local/share/icons`, 1 whose theme has only a `-symbolic` version, 1 with
no icon installed anywhere; no SVG or PNG refused by the caps at any size from 16 to 178
px. Separately: the icon folders' listings were kept for the whole session, so an app
installed while the shell ran kept the generic icon until the next login; Sound and quick
settings matched a stream only by its shown name (one of three live streams matched
nothing while its PipeWire properties named its app); ten copies of the entry-to-icon code
and three different matchers.

Built (proposals 1 to 6, approved):

1. `IconLoader::refresh` forgets the listings, index files and misses (kept rasters stay);
   the shell calls it when `Apps::rescanned` gives a new list; `set_theme` does too.
2. `sash_ui::icon::resolve`: `app_icon`, `window_icon`, `stream_icon`, `entry_icon`,
   `named_icon`, built on `Chain` (candidates tried in order at each size by `ChainIcon`).
   `Apps::for_app_id` gained the reverse-dotted and program rules and the preference
   order; `Apps::for_program` serves System monitor's matcher; `Apps::for_stream` serves
   Sound and quick settings. `wpctl inspect` runs once per new stream id (node, then its
   client), about 6 ms each, on the system thread; `parse_inspect` keeps four keys only.
   Notification banners and the lock screen's cards resolve the note's icon name, then
   the app its desktop-entry hint (or name read as an id) finds; a picture a note carries
   is still shown on the banner and never on the lock screen. The X11 instance is not
   passed (it needs a protocol change): later, with launch-token matching.
3. `IconLoader::session_with(home, data_home, data_dirs)`: the user's `~/.icons` and
   `$XDG_DATA_HOME/icons` (trusted as the user's files; the whole data home is trusted
   so the user's Flatpak and absolute paths there work), /usr/share/icons, root-owned
   `$XDG_DATA_DIRS/*/icons`, Flatpak's exports, /usr/share/pixmaps.
4. A window of no installed app tries its app id, then lowercase, as names.
5. The chain: Icon= (a checked path, then its file name), `-symbolic`, dash-stripping (at
   most 8), the category's generic (`applications-multimedia`, `-development`,
   `-science`, `-games`, `-graphics`, `-internet`, `-office`, `-system`, `-utilities`,
   `preferences-desktop`), `application-x-executable`, Sash's glyph.
6. `IconLoader::entry_path`: the absolute-path rules (png/svg, no "..", canonical, a
   regular file, a trusted folder and its owner, the same st_dev as that folder).
   Software's `FileIcon` no longer multiplies the size by the scale a second time.

Goldens re-blessed (the generic program icon now shows where a test app has no icon;
drawn from a fixture theme, sash-ui/tests/fixtures/icons/hicolor, whose
application-x-executable is our own SVG (Apache-2.0, simple shapes), so they never read
the host's themes; Settings tests pass it through `SettingsApp::with_icon_loader`, the
dock tests build their loader from it; hicolor because every theme ends there, so a
test that sets the icon theme still finds it): settings-apps-dark-x1,
settings-apps-installed-dark-x1, settings-apps-uninstall-dark-x1,
settings-notifications-apps-dark-x1, settings-notifications-apps-light-x1,
settings-updates-dark-x1, settings-updates-light-x1; the dock's window tiles with no app
(sash-shell): dock-dark-x1, dock-34-dark-x1, dock-89-dark-x1, dock-second-dark-x1.5,
dock-sharing-dark-x1, dock-sharing-light-x1, dock-tray-dark-x1, dock-tray-light-x1,
dock-workspaces-dark-x1, dock-workspaces-light-x1, dock-workspaces-left-dark-x1; and
Software's at scales 1.5 and 2, whose icons were drawn at twice the size and cut (the
FileIcon fix): software-discover-dark-x1_5, software-discover-dark-x2,
software-discover-light-x1_5, software-discover-light-x2, software-online-app-dark-x2.

Tests: sash-ui/tests/app_icons.rs (refresh, user roots, absolute paths with "..", a link
out, a FIFO, the wrong owner, xpm and another mount, every matching rule and the
preference order, programs, streams, the chain step by step, windows with no app, nothing
printed); sash-shell's audio tests (parse_inspect, inspect once per stream through a
stand-in wpctl).

## Monitor brightness B1 to B3 (owner, 2026-12-20), as built

The owner's answers to the investigation above: the display-controller uaccess rule
(option c), the two keys under "monitors", the relay through sash-wm, the keys moving
every display, the gamma fallback kept per connector, the design values as PROPOSAL.

- **sash-wm** (`sash-wm/src/brightness.rs`):
  - `monitor.<connector>.brightness` and `.brightness_via` are per-output keys of
    display_mode.rs, sent at bind and on change.
  - The shell claims a display with `brightness_via` ddc or backlight and releases it
    with software. sash-wm answers the claim, else software where the DRM head's ramp
    can be set, else none (nested, tests).
  - A claimed display's value is relayed and kept in memory only. A software value is
    saved per connector (`OutputSaved.brightness`, only below 100) for real displays,
    and kept for the session otherwise.
  - `monitor.brightness_read` comes from Settings only, is relayed to every client and
    is never stored.
  - The shell's connection closing drops its claims (`brightness_shell_gone`), so a
    crashed shell leaves no display stuck. A display unplugged forgets its claim.
- **Gamma** (`night_light.rs`, `backend/drm/mod.rs`):
  - `ramp_dimmed(size, kelvin, brightness)` multiplies the warmth by (p/100)^(1/2.2).
  - Each head keeps `(kelvin, dim)` as one look. The ramp is set only when that look
    changes, and restored at exit when either part is set.
  - The night-light ramp and the dim share the one GAMMA_LUT.
- **The shell:**
  - `system/ddc.rs`: the codec, the waits (40 ms before a reply, 50 ms between
    messages), 3 tries within 1 s, flock against ddcutil, and `I2cDev` (`I2C_SLAVE`
    through nix's `ioctl_write_int_bad!`, then plain read and write).
  - `system/displays.rs`:
    - Discovery: the `ddc` link, the DP AUX children, or NVIDIA's adapters matched by
      EDID, with identical EDIDs refused.
    - One worker thread per monitor with a latest-value slot, a write at most every
      250 ms, the newest value taken again after the wait, and 3 strikes before the
      monitor is Lost.
    - The "sash-ddc" manager probes a connector once per connection.
  - `shell/lights.rs`:
    - The claims, writing sash-wm's value to a driven monitor when it differs from
      the last written.
    - Quick settings' bar (the dock's display) and the list of the other displays.
    - The keys (every display ±5, clamped, the indicator showing the active display),
      and the indicator's own drag.
    - Reads when quick settings or Settings > Displays opens.
    - A laptop's eDP, LVDS or DSI panel is claimed as backlight when logind answers.
- **Settings > Displays:** a Brightness row after Orientation, with a slider of 21
  stops and the percentage, and the line for each way. Opening the page sends
  `monitor.brightness_read`.
- **Data:** data/udev/60-sash-ddc.rules and data/modules-load/sash-i2c-dev.conf,
  installed by tools/install-sash.sh under /usr/lib. When they are new or changed, it
  also runs modprobe and an i2c-dev-only udev trigger.
- **Tests:**
  - The stand-in monitor with a fake clock: busy, NAK, bad checksum, slow, a lying
    maximum, ignored writes.
  - Fake sysfs trees: a ddc link and AUX, NVIDIA matched by EDID, identical EDIDs.
  - The latest value wins with one write in flight (never closer than 250 ms, the last
    value written).
  - The manager threads.
  - Monitor names never in what is printed.
  - The relay and its refusals; a display plugged in again keeping its value.
  - The real shell with a stand-in bus in sash-wm's harness: the claim, Settings to
    the monitor, the keys across displays, the read request, the shell gone.
  - The ramp with night light.
  - Quick settings goldens (shut, open, light) and the Displays goldens with the new
    row.
- **Only the owner's hardware can verify:**
  - the real `/dev/i2c-N` ioctl path;
  - which NVIDIA bus answers for HDMI-A-1;
  - whether the monitor answers VCP 0x10 (DDC/CI on in its menu);
  - whether NVIDIA's I2C needs the `NVreg_RegistryDwords` workaround.

## Notifications redesign (mockup 58): investigation (2026-12-20)

docs/notifications-redesign-investigation.md; the values are in docs/design.md,
"NOTIFICATIONS (mockup 58)" (all PROPOSAL). Nothing is built. Waiting for the owner.

- **The mockup:** 30 kinds on one frame, a toast that is the dock's glass with a
  six-layer edge (two shadows, three hairlines).
  - The toast: 377 wide, padding 13, radius 21; icon 34, title 2 lines, body 3 (8
    opened); 21 from the top and right, 13 apart.
  - What it adds: buttons, a More menu past three, an inline reply field, a 55
    picture, a progress bar with Cancel, Now playing, system notices with a glyph
    plate, piles per app, a summary after Do not disturb.
  - A list with cards, piles and opened groups in the calendar popover.
  - Dark only.
- **Compared with today:**
  - The frame, the list, the placement constants and the time words change.
  - The screenshot card exists as drawn (mockup 56).
  - New: More, reply, progress, piles, the DND summary, Now playing, expand, critical
    over full screen, waiting under full screen, sounds, the slide.
  - Shadows are drawn by no Sash surface yet, and need input regions in sash-ui.
- **Rule conflicts for the owner:**
  - body lines (2 → title 2, body 3, opened 8);
  - 3 actions (→ More, up to 8);
  - the confirmed Open button against a click on the toast;
  - Close only under the pointer ("No hidden controls");
  - "no markup is parsed";
  - "never file paths or URIs" (image-path, sound-file);
  - the 89 x 89 picture cap (→ 144);
  - "a banner stays 5 s" (→ a duration setting, app times clamped to 2 to 30 s);
  - "a banner never takes the keyboard" (inline reply).
- **Optional:** inline reply, progress, piles and groups, the DND summary, sounds (a
  setting, pw-play or a crate, sound-theme-freedesktop), Now playing (a third MPRIS
  place), the slide (compositor or one surface; 144 or 233 ms, not 160), shadows,
  full-screen rules, the list's place, the font, light values, new system senders.
- **Steps, each with a report and a STOP:**
  - N0: input regions, shadows and line boxes in sash-ui.
  - N1: toasts restyled.
  - N2: new behaviours, each as approved.
  - N3: the list.
  - N4: Now playing.
  - N5: other senders, investigated first.
  - Goldens for every kind (dark, light; scales 1, 1.5, 2) and leak tests for every
    client string, the reply text included.

## Launcher search ranking (owner, 2026-12-20), as built

- Was: every listed app whose name, generic name or a keyword contained the query, in
  alphabetical order ("fi" gave Calculator, by a keyword, before Files).
- Now `ClientText::match_rank` (sash-text, gives back only a rank) and the launcher's
  `search_rank`: name ranks 0 to 5 (whole, start, a later word's start, initials from two
  letters, inside, word-start pieces in order such as "symo" for "System monitor", bounded at
  16 words and 64 letters, decided by a small table so hostile names cost nothing), generic
  name 10 to 14, keywords 20 to 22 (word starts only, so "nan" no longer finds "finance").
  Ties: the shell's recents (newest first), the shorter name, the list order.
- Tests: sash-text `match_ranks`; sash-shell `search_tests` (the owner's two examples, recency).

## Copied app entries on the desktop (owner, 2026-12-20)

- A full copy of an installed app's entry (Steam's 7.5 KB steam.desktop, copied to
  ~/Desktop) showed as a text file: only Sash's own X-Sash-App shortcuts (4 KiB cap) were
  apps. Now a regular file named exactly as an installed app's desktop file id stands for
  that app; the file itself is not read, so its Exec never runs (the installed entry is
  launched, as for X-Sash-App). A copy under another name, or naming no installed app,
  stays a plain file. Steam's per-game shortcuts (steam://rungameid) are such plain files
  (known limit). Test: shortcut `a_copied_entry_named_by_an_installed_id_is_a_shortcut`.

## Xwayland idle end ended running apps (owner, 2026-12-20), fixed

- The owner's Steam crashed (steamwebhelper SIGSEGV after "X connection to :0 broken"):
  the session log showed "no X11 app left: ending Xwayland" 35 s after every X11 start.
  /proc/net/unix lists a socket by the name it was bound at; the display's socket is bound
  as `.X<n>-sash-new` and renamed over `X<n>` (at a renewal), so its accepted connections
  carry the fresh name and counting `X<n>` found none. Now every name sash-wm binds or moves
  the socket to counts (X<n>, the fresh and the aside names). Test
  `connections_to_a_renamed_socket_count` checks it against the kernel's own table.



## Notifications redesign, as built (owner, 2026-12-20)

Steps N0 to N4 on the branch, one commit each (CLAUDE.md "Notifications redesign").

- N0: sash-ui input regions (`Ctl::set_input_region`), box shadows (`ShadowMask`,
  `Canvas::shadow`, drawn only outside the shape), slanted and underlined text
  (sash-text `Style::slant`, a 12-degree shear; sash-ui underline from the line's ascent).
  sash-wm test: a layer surface takes the pointer only in its input region.
- N1: the toast (banner.rs), the markup parser (sash-text markup.rs, StyledText and
  `wrap_styled`), the toast colours in sash-theme (`Theme::toast()`, a test reads the
  design.md line), the centre's clamp (2 to 30 s), 8 actions, pictures kept at 144, the
  displacement rule, the full-screen hold, the 233 ms slide.
- The slide: each toast keeps its own top-layer surface and the shell animates its top
  margin on a 16 ms timer. One surface for the whole stack would need several blur
  regions per surface (a sash_blur_v1 change and new sash-wm code: more trust surface for
  no gain), so the per-surface approach was chosen.
- N2: inline reply (Keyboard::Exclusive only while the field shows; the time is held),
  progress, piles, the Do not disturb summary (the shell's own note with Show them),
  sounds (`notifications.sounds` through sash-wm's settings, the protocol text, Settings'
  switch; pw-play on a reaper thread, one at a time). Capabilities now: body,
  body-markup, actions, icon-static, persistence, inline-reply, sound.
- N3: the calendar's list (critical first, piles and groups, Clear per card and per
  group, "N new" since the list was last closed, scrolling past 377).
- N4: the Now playing toast (a track change is told by the player, title and artist,
  not `mpris:trackid`, which the media worker does not read).
- One toast per song (owner, 2026-12-23): the app's own toast is known as the player's by
  any name either gives or the installed app both lead to, and as the song's by the title,
  or title and artist, in its summary, or in its body under a heading such as "Now
  playing". A note of the playing app that names no known song waits 300 ms (PROPOSAL) for
  the player's news, because it often comes first; one already shown goes when they come.
- Sounds only with a toast (owner, 2026-12-24: pops at random). A note used to sound when it
  arrived, so every new song did, and so did notes behind a full-screen window. Now the
  centre reports a toast once, when it first comes on the screen, and the shell sounds
  100 ms after it is drawn if it still shows: one sound for all that came together (a
  critical one's first). Toasts that waited behind a full-screen window sound once, together,
  when they show; ones that already sounded do not again. Silent: Now playing; a player's own
  toasts, unless critical, of a known category, or from a browser or messaging app; updates;
  what is closed at once; anything while locked. The sounds are given to the shell by main.rs
  only (`with_sounds`): before, every sash-wm test that showed a toast played a real one. A
  sound that has not ended after 8 s is stopped. Each one played logs "notification sound"
  with new toast, critical, category or named by the app, and nothing else.
- Known limits: "held" counts any display's focused full-screen window; the toast's
  More menu grows the surface rather than being a popup; Now playing cannot Raise a
  player with no window (no MPRIS Raise call); pile edges are not blurred; light values
  are PROPOSALs.

## Choosing the GPU (owner, 2026-12-22), as built

- On a machine with an AMD iGPU and an NVIDIA card, udev's primary GPU is the iGPU
  (`boot_vga=1`). Once the kernel numbered the cards the other way round (amdgpu card1,
  nvidia card0), sash-wm drove the iGPU, found no connected connector and exited with
  "no connected display" at every login, while the monitor sat on the NVIDIA card's
  HDMI.
- `choose_gpu` keeps the primary only when one of its connectors reports `connected`
  in `/sys/class/drm/cardN-*/status`; else it takes the first GPU on the seat that
  does; else the primary (or the first GPU), which then says why it stops. Still one
  GPU is driven. Test: `the_gpu_with_a_display_wins_over_an_empty_primary`.

## The session log and Force quit (owner, 2026-12-22), as built

- The session log (`sash-wm/src/session_log.rs`): a freeze left nothing to read because the
  login manager overwrites its log at the next login. On DRM (never the login screen, nested
  or tests) sash-wm's log and the shell's stderr (through a pipe) also go to
  `~/.local/state/sash/logs/session.log` (0600, the folder 0700); `session-1.log` is the
  session before, up to `session-4.log`. Stdout is unchanged.
- Its own thread writes (a queue of 4096 lines, never waited for; excess lines are dropped)
  and syncs at most every 2 s, so the main loop hanging does not lose lines and a hard reset
  loses about 2 s. At 4 MiB the middle goes: the first 512 KiB and the last 2 MiB stay.
- SIGTERM, SIGINT and SIGHUP are blocked at the very start of `main`, before this thread
  (`sash-wm/src/signals.rs`, 2026-12-23): it used to be started first and did not block them,
  so one of them could end the process at once, with settings and log lines lost. Every fork
  gives its child an empty mask back, so the shell, the apps, Xwayland and Orca can be
  ended with them; before, everything sash-wm started had them blocked. A second one while
  sash-wm is ending changes nothing.
- An error that ends sash-wm ("no connected display") is in the log too. Panics in sash-wm
  and sash-shell are written by place, with the message only when it is fixed text.
- Known limits: other first-party apps' stderr and what the kernel or driver says are not in
  it (`journalctl -k`); a sash-wm that hangs writes nothing about the hang itself.
- Force quit (`sash-wm/src/force_quit.rs`, sash_shell_v1 version 24 `force_quit`): the dock
  menu's last row. A Wayland app's process is held by a pidfd from when it connected; a
  first-party app's is the one sash-wm started; an X11 app's comes from the X server (XRes),
  asked on a thread. SIGKILL; with no process left to kill, a Wayland app's connection is
  cut. Refused while locked; never the shell or sash-wm. Logs hold the pid only.
- System monitor already had Force quit (Shift+Delete) and "Not responding". The dock menu
  does not show "Not responding" (sash-wm pings only while System monitor is open).
- Tests: rotation, modes, lines on disk while running, the size cap, no colours, panics
  without their text; a frozen helper process killed while another app's window stays, the
  connection cut with no process, locked and unknown identifiers; the row asking once.
  Not tested: Force quit of an X11 app end to end (the tests' X11 clients live in the test
  process, which is refused).

## Keyboard layout at the lock and login screens, mouse acceleration (owner, 2026-12-22), as built

- The input group was already built (docs/gpu-games-input-investigation.md, section 3.1);
  these close three of its gaps. Not built: several layouts with a key to switch, separate
  speeds for mice and touchpads, left-handed buttons.
- The lock screen's layout label is `keyboard.layout`'s first layout, else the
  environment's (it read only the environment). Typing there always used the setting.
- The login screen uses the chosen user's layout and names it: the shell writes it to
  `/var/lib/sash/greeter/<uid>/keyboard` (two lines, 0644, xkb names only) when it changes,
  on a thread; the greeter reads it by the picture's trust rules and sets it through
  `sash_settings_v1`, where its role may set the two keyboard keys and nothing else. An
  emptied layout gives the environment's keymap back.
- `pointer.acceleration` (on, off; default on), Settings > Keyboard and mouse: on is the
  device's own default profile, off the flat one; never on a device that taps.
- Tests: the label, the shared file (bad contents, taken away), the greeter picking users,
  the greeter's rights and the keymap, acceleration on mice only (a stand-in device).
  Not run on hardware: the real login screen, a real mouse.

## The tray popup (owner, 2026-12-22, mockup 60), as built

- Which icons are in the dock and which in the popup is the user's choice
  (`sash-shell/src/tray/places.rs`): at most five in the dock (a sixth pushes the last into
  the popup), a new app goes into the dock while fewer than three are there. Places and
  order are kept in `~/.local/state/sash/tray` (0600) as keyed hashes of the item's id and
  its program's file name (many apps share an id); never a name. When returning apps make
  more than five, the last ones show in the popup and keep their place.
- The popup (`tray/popup.rs`) is an overlay layer surface like quick settings: the arrow
  again, Escape, a press elsewhere, activating an icon or choosing a menu row closes it. A
  press on the tray's own icons keeps it open, so they can be dragged into it. Arrows,
  Enter and the Menu key work in it.
- Passive items are no longer hidden. An item asking for attention steps in beside the
  arrow until it stops (at most five).
- Passed to the app: a middle click (SecondaryActivate, with a token first), the wheel
  (Scroll, 120 a whole notch), a right click on an item without a menu (ContextMenu; when
  it fails, a menu with Sash's row alone). The label's second line is the ToolTip's text,
  its first line, without markup. OverlayIconName is drawn over the icon.
- Dragging is the compositor's drag with a private type, so an icon crosses from one
  surface to the other; a drop anywhere else, or Escape, changes nothing.
- No protocol change and no change in sash-wm.
- Known limits: the horizontal wheel is not passed on; an overlay is drawn on full-colour
  icons only; two icons with the same id and program are told apart by the order they
  started in; ContextMenu gets no position (Wayland has none), so an app draws
  its menu where it likes.
- Tests: the places (filling, pushing, returning, the file), the grid, the keys, the calls
  on a private bus, goldens (dark, light, scale 2), and the real shell in sash-wm: opening,
  the ways it closes, attention, the label, the menus, drags both ways. Not tried with real
  apps.

## The menu on your name and showing the desktop (owner, 2026-12-22, mockup 61), as built

- The launcher's name is a button (`Request::AccountMenu`) with a menu
  (`Menu::for_account`): Account settings, Lock, Log out, and the other people. The
  launcher stays open when the menu closes. The power menu is unchanged (the mockup only
  proposes taking Lock and Log out out of it).
- Account settings opens Settings on Users: the shell sets `settings.page` to `users` (other
  pages since design 78, below), which
  sash-wm passes to Settings only (kept at most 13 s for one that is starting). It is a
  request, not a setting: never stored, and only the shell may send it.
- People (`system/people.rs`): AccountsService's users and logind's sessions on this seat,
  read on their own thread when the launcher opens. Someone whose session runs can be
  switched to: yours is locked, and only once sash-wm says `locked` does logind's
  ActivateSession run. Someone with no running session is shown disabled, "log out first":
  no display manager shows a login screen beside a running session. No guest row: Sash
  has no guest account.
- Log out (this menu, the power menu and quick settings) asks every window to close and ends
  the session when none is left. After 3 s with some still open it asks, naming them;
  Cancel keeps the session, "Log out anyway" ends it, and it ends by itself once they
  close. Locking drops the question. Only an app knows whether its work is saved, so the
  question lists what is still open. mod+Shift+E still quits at once.
- mod+D (`sash-wm/src/show_desktop.rs`) minimizes every window on every monitor's shown
  workspace and gives the desktop the keyboard; pressed again with nothing shown it
  restores exactly those: tiles to their own leaves, floating windows in their order,
  fullscreen again, the keyboard where it was. If a window was opened in between, the
  press puts that away and only that comes back. Ignored while a tile is dragged.
- Tests: sash-wm tests::show_desktop, tests::account_menu (the real shell and Settings,
  stand-in people), system::people on a private bus, goldens (dark, light, scale 2). Not
  tried: a real switch between two people's sessions, and logging out with real apps.

## Secret Service K1, the keyring dialog (owner, 2026-12-22), as built

- docs/secret-service-investigation.md, option a: the installed Secret Service (oo7 here,
  gnome-keyring on trixie) keeps the passwords; Sash draws its dialog. sash-shell serves
  `org.gnome.keyring.SystemPrompter` on the session bus (`sash-shell/src/keyring/`), only
  when sash-wm runs the session, asking for the name without replacing another owner.
- Only the connection owning `org.freedesktop.secrets` may ask; when that owner goes, its
  questions go. One question at a time, at most 8 waiting. A callback that does not answer
  within 25 s is dropped and the next one gets its turn.
- The password travels encrypted (the services' "sx-aes-1": Diffie-Hellman over RFC 3526's
  1536-bit group, HKDF-SHA256, AES-128-CBC). Public keys of 0, 1 and p-1 are refused.
  Crates approved for sash-shell only: aes 0.8, cbc 0.1, crypto-bigint 0.7 (with cipher,
  inout, ctutils, cmov, cpubits); ring and base64 were in the tree. tools/check-deps.sh
  proves sash-wm holds none of the first three.
- The dialog: a password, a new password (typed twice), or yes and no (starting on Cancel).
  An empty password is not sent. After an answer it stays until the service says what is
  next, so a wrong password is asked again in place; Cancel then lets the question go.
- Locked: nothing shows and what was typed is dropped; the question waits and comes back
  after the unlock. The screen reader gets no typed characters while a field shows.
- Password fields (sash-ui, so also the lock screen, the login screen and the polkit
  prompt): the text no longer leaves copies in freed memory while it is typed; it is moved
  out for use and overwritten after.
- Found on the way: Tab did not reach the buttons of the polkit prompt (its card was one
  group, where Tab moves past and arrows move inside); it does now.
- Tests: the exchange against values from an independent model; the service on a private
  bus with a stand-in keyring; the dialog in the harness (typed, cancelled, locked,
  unlocked); goldens. By hand (`--ignored the_real_oo7`): the real oo7 0.7.3 on a private
  bus with an empty home makes a keyring, refuses a wrong password, opens with the right
  one.
- Known limits: pinentry-gnome3 and gcr's ssh-agent use the same dialog and are refused.
  oo7 0.7.3 keeps the path of a cancelled Unlock (`pending_unlocks` is cleared only by an
  unlock), so after Cancel later Unlocks of that keyring get a dead prompt until oo7 is
  restarted: its bug, not worked around. oo7 takes any password for an empty keyring.
  Not tried on the owner's session. gnome-keyring: tried in the Arch guest (2026-12-27); a new
  password there needs `password-strength` in the answer, or it asks whether to keep the
  passwords unprotected (Sash sends it since).
- Next, each asked first: K2 (the login screen and Flatpak), K3 (NetworkManager), K4 (a
  Settings page).

## Tray icons glide (owner, 2026-12-22), as built

- Rearranging the tray's icons glides as the dock's tiles do (`tray/popup.rs`, `glide`):
  dragging one, the others slide out of its way; let go, it slides from the pointer into
  its place. In the dock and in the popup, also for "Show in the dock" and "Hide in the
  popup". Only the drawing moves; drops are judged at the final places.

## The emoji picker (owner, 2026-12-22, mockup 68), as built

- Super + . (nested: Alt + .) opens and closes it. sash-wm decides where and how
  (`sash-wm/src/emoji.rs`), the shell draws it (`sash-shell/src/emoji`,
  `shell/emoji.rs`) on an overlay surface that never takes the keyboard: the app keeps its
  text cursor, and while the picker is open the keys go to the shell. sash_shell_v1 version
  25: `emoji_picker_show`, `emoji_picker_hide`, `emoji_picker_key`; `emoji_picker_pick`,
  `emoji_picker_close`, `set_text_selection`.
- Four ways in: an app that says it has a text field (zwp_text_input_v3, now open to every
  client, `text_input.rs`): beside its text cursor, committed as text; an app that says
  nothing (X11 apps, some others): beside the pointer, typed as a key through a keymap with
  one key added; nothing to type in: in the middle, copied, with a notification; a password
  field: it does not open. Never while locked.
- Sash's own apps say where their text cursor is (sash-ui `App::text_cursor`,
  `app/text_cursor.rs`): only the place and whether it is a password.
- The emoji come from Unicode 18.0 and the CLDR annotations (`tools/emoji-data.py` makes
  `sash-shell/data/emoji.txt`; the licence is beside it and in NOTICE), with English and
  Danish names and words, both searched. An emoji the installed font cannot draw is left
  out. The list is made when the picker opens and dropped when it closes. Offline.
- Search: the name first (whole, its start, a word's start), then the other words.
- Kept in `~/.local/state/sash/emoji` (0600): what was picked (144 at most, 18 shown, most
  used first) and the last skin tone per emoji. Settings > Privacy > Emoji you picked clears
  the picks, with Undo. Never logged or recorded.
- Tests: `sash-wm/src/tests/emoji.rs` (every way in, the real shell and a real sash-ui app
  end to end), sash-shell's `emoji` unit tests, goldens `emoji-*` (skipped, and saying so,
  without Noto Color Emoji), Settings' clearing test.
- Known limits: no dead keys, compose or paste in the picker's search; the copied notice is
  not shown during Do not disturb (the copy still works); the picker is not told to a screen
  reader yet (accessibility step A3); an app that ignores keymap changes may show nothing
  for a typed emoji. No input method support: text-input is used for the picker only.
- The colour emoji font is also looked for at Arch's path, so emoji show in colour in Sash's
  own text there too.
- Not verified on the real screen: real apps (Firefox, Electron, terminals, X11 apps).

## Software's new look (owner, 2026-12-22, designs 62, 64 and 65), as built

- sash-software drawn again from the three designs; values in docs/design.md ("SOFTWARE").
  `app.rs` holds the state, the history and the keys; `app/browse.rs` Discover, categories,
  New and updated, search and makers; `app/details.rs` the app page, screenshots, reviews and
  what an app can reach; `app/manage.rs` Installed, Updates and the dialogs; `app/parts.rs`
  the rows, buttons and coloured blocks. Kept: Sash's bar, no account, no writing reviews,
  the flatpak worker (one job at a time, finished after the window closes).
- From the catalogue now also: brand colours, developers, verified, release notes and dates,
  and which apps share a maker or a category. All client text or data; caps as before.
- One new request while `software.online` is on: Flathub's app of the day
  (`https://flathub.org/api/v2/app-picks/app-of-the-day/<date>`), once a day, 4 KiB at most,
  kept with the ratings and deleted with them. It says nothing about the user but the
  address asking. Settings > Privacy names flathub.org.
- Free space is read with `/usr/bin/df` on the flatpak worker before a download starts.
- Icons: eight more Tabler glyphs (96 in all). `sash_theme::on_brand` picks the text and
  buttons on an app's colour; a test tries 5832 colours against 4.5:1.
- Keys: Ctrl+F search, Alt+Left and Alt+Right back and forward, Ctrl+R check for updates,
  Ctrl+B the sidebar, Down from the search into its list, the arrows and Escape in large
  screenshots.
- Checked against the real catalogue (a debug build): loading 0.65 s off the UI thread,
  building a page at most 18 ms, drawing it at most 21 ms.
- Not verified: a real install, update and removal in the new pages.

Pin to the dock, "download finished" and automatic updates (owner, 2026-12-23), as built:
- Software tells the shell through sash_settings_v1, as `settings.page` does the other way:
  `dock.pin` and `software.finished`, each with an app id. Only Software may send them,
  sash-wm checks the id and passes it to the shell only; nothing is kept or logged. The
  shell reads the app list again and acts only on an installed app.
- Pin to the dock is left out of the menu once the app is pinned; Software reads the shell's
  `pinned` file for that (at most 16 KiB) and never writes it.
- An install that ends after the window was closed: the shell's own notification (the app's
  icon, Open). It follows Do not disturb and the lock screen like any app's notification
  (counted there, kept in the list), unlike a drive's, which is not shown while locked.
- `software.auto_update` (on, off; default off), changed on the Updates page. While on, the
  shell starts `/usr/bin/sash-software --update-closed` (no window, a clean environment) when
  24 h have gone since the last time, NetworkManager says Wi-Fi or a cable is connected and
  not metered, no Software window is open, and the shell has run for 5 min (PROPOSAL). The
  time is in `~/.local/state/sash/software-updated`. Only when sash-wm runs the session.
- That run asks flatpak for updates and, before each app, what runs; it updates the closed
  apps one at a time and ends. When flatpak cannot say, nothing is updated.
- Known limits: an update that asks for more access is accepted, as `flatpak update` does;
  shared parts are updated only with the apps that use them; a run that fails is tried again
  the next day; without NetworkManager nothing is updated by itself. Not verified: a real
  automatic update, and the notice after a real download.

- Not built: updating apps by themselves (a new setting), Pin to the dock from Software and
  the notice for a download that ends after the window closed (both need a way to the shell).
  Not verified: a real install, update and removal in the new pages.

## Disk Map (owner, 2026-12-22, design 69), as built

- A sub-page of Settings > Storage, and one for each other drive. Values: docs/design.md
  ("DISK MAP"; it was called "Folders by size" until 2026-12-23). In sash-settings: `treemap.rs` (the squarified layout, pure),
  `count.rs` (the count, pure but for reading folders), `disk.rs` (whose a path is, the
  Trash, opening things; `Backend` is the real computer or a made-up one),
  `app/storage_map.rs` (the page).
- Counting starts when the Storage page opens, on a few threads ("Storage counts faster"
  below), and stops when Storage is left, Settings closes or Stop is pressed. It stays on one file system, never follows links,
  counts a file with several names once, and reads what is used on the disk (blocks), not
  file lengths. The map fills twice a second. What the disk reports as used and the count
  did not find is one grey box ("Still counting", then "Could not look inside"), so the
  boxes add up to what the disk reports. Files that share their space (copies by reference,
  compression) can add up to more; the row then says so.
- Memory is bounded: the 89 biggest entries of a folder are kept by name, at most 100 000 in
  all; the rest only as numbers. A finished count is kept in memory until Settings closes and
  shown again at once; it is never written to disk (names are the user's), so unlike the
  design's "last count kept" a new Settings counts again.
- Kinds go by the place, as the Storage page counts them (Downloads and Music are documents,
  Projects is other); on another drive by the file's ending. A folder that belongs nowhere
  in particular takes the kind that fills more than half of it. Storage now counts Flatpak
  apps' data and Steam as apps, so the two agree.
- The Trash goes through sash-files (`ops::trash`, `restore`, `empty_trash`;
  sash-settings depends on that crate, no cycle, nothing new from outside). Only what is the
  user's own: never the system, an app's files, the home folder or the folders apps need
  (`.config`, `.local`, `.local/share`, `.local/state`, `.var`; PROPOSAL). No button, no
  menu row, Delete does nothing, and the worker checks again before it moves anything. Not
  while counting. Undo puts it back; Empty Trash asks first and empties the whole Trash.
- Keys: arrows between boxes, Enter goes in or opens, Backspace goes up, Delete, Ctrl+C the
  path, Alt+Enter Properties, the Menu key. Show in Files and Properties go through
  org.freedesktop.FileManager1 with an activation token.
- Names and paths are client text: never logged, no Debug output.
- Known limits: a folder's line says when it last changed, not when it was opened (counting
  reads folders); a folder under 64 KiB, or past the cap, has no map of its own and opens in
  Files; the sizes of three kinds are under 4.5:1 in dark (docs/design.md).
- Not verified: a count of a real disk (time and memory), a real drive, a real Trash, and
  the look and the zoom on the real screen.

## Storage counts faster (owner, 2026-12-23), as built

- The cause: the page waited for one answer that came only when everything was read. One
  thread walked the home folder, then walked Flatpak's, Steam's and the Trash's folders in it
  a second time, for at most 30 s; a big home always took the whole 30 s and was then called
  an estimate. The question also waited behind the other pages' slow reads (one worker), and
  the map then read the whole disk again.
- Now: the drive's total, used and free, the other drives and the Trash's number of items are
  read on their own and show at once (until then, what the sidebar has). What fills the
  drive is the Disk Map's count, shared by both pages: the rows and the bar fill in after
  0.1 s and then twice a second; there is no time limit and no estimate. "System" is what was
  found of it, and at the end everything used that is not another kind.
- One count a visit to Storage; going to the map and back keeps it. Opened again in the same
  Settings, the last finished count shows until the new one is finished. Emptying the Trash
  or a change on the map during a count starts it again.
- The count (`count.rs`): each folder is read once, one question to the disk an entry, by
  half the processors but at most 4 threads (nice 10, which also lowers their turn at the
  disk). They take folders from one list, the last found first; a finished folder goes into
  the one above, tidied. The rules are unchanged: one file system, a file with several names
  once, 89 names a folder and 100 000 in all.
- Measured (release, made-up tree of 300 000 files of up to 4 KiB in 15 000 folders, XFS on an
  NVMe drive; cold: the caches of the measuring group reclaimed, not the drive's own):
  before 1.19 s cold and 0.49 s warm with nothing shown until the end; now 0.30 s and 0.12 s
  with the first figures after 0.1 s (one thread 1.16 and 0.45 s, two 0.59 and 0.24 s, eight
  0.16 and 0.07 s). `find` alone takes 1.20 s cold.
- Not verified: the owner's real disk, a hard drive, btrfs.
- Keeping only the five sums on disk between two runs of Settings is a proposal, not built.

## Show all files on the Disk Map (owner, 2026-12-23), as built

- The map opens and counts without a password. "Show all files" runs
  `/usr/bin/pkexec --disable-internal-agent /usr/bin/find -P <mount points> -xdev -printf
  '%D %i %n %b %y %p\0'`: no shell, an empty environment, only mount points that are in the
  kernel's list. polkit asks through Sash's agent; Settings never sees the password and no
  code of Sash runs as root (`count/all.rs`).
- find's fields (device, inode, links, blocks, type, path) are what the ordinary count uses,
  so the sums, kinds, hard links and subvolumes follow the same rules; a test compares the
  two trees. Subvolumes are named first, so each is read as itself. find uses one thread.
- The output is untrusted: records end with a NUL (names with newlines or invalid UTF-8 are
  fine), over 64 KiB they are left out, and the memory caps are the same. A record that comes
  out of order still adds up. The error output is only searched for pkexec's "No
  authentication agent".
- Stop and leaving close the pipe: this process may not signal root's find, which ends at its
  next write. While the password is asked for, pkexec is still the user's and is killed. It
  is always waited for, on the count's thread.
- Refused, dismissed, no agent, not installed: the map stays, one sentence says why.
- The result is in memory only and stands until Count again, also on the Storage page (which
  then does not count by itself). It adds nothing to delete: the Trash's rules and the
  worker's check of who owns a file are unchanged.
- Packages on Debian 13: pkexec and polkitd (findutils is essential). No policy file is
  installed, so the prompt has polkit's own wording.
- Tests use a script in place of pkexec. Not verified: a real password, a real root find, its
  time, and the prompt's look.

## Calendar, as built (owner, 2026-12-22, designs 66 and 67): step 1, on this computer

- The crate and binary sash-calendar, shown as "Calendar", with the owner's calendar.svg.
  Started by sash-wm like the Calculator: /usr/bin/sash-calendar, `Role::Calendar` (Files'
  small role: reads the settings, asks for blur), `start_calendar` (sash_shell_v1 version
  26) and the app value `calendar`; several windows. A second start brings it forward. The
  dock's calendar popover opens it with Open Calendar once it is installed. No new setting,
  keybind or outside crate.
- Views: Day (with the details in a pane), Week, Month, Schedule, Year, Search and Your
  calendars; the small month and the calendars in the sidebar. Values: docs/design.md
  ("CALENDAR").
- Modules: `date` (days, ISO weeks, zones both ways), `repeat` (the rules and the days they
  fall on), `ical` (the text format), `store` (the files, changes, undo), `arrange` (events
  side by side, bars in lanes), `phrase` (the new event's line), `app` and `app/` (the
  window).
- The store: one iCalendar file per calendar, `$XDG_DATA_HOME/sash/calendar/<id>.ics` (0600,
  the folder 0700). The calendar's name, colour and whether it shows are properties in it.
  What Calendar does not know (alarms, other programs' properties, rules it cannot read) is
  written back unchanged. Caps: 8 MiB a file, 34 calendars, depth 8, 50 000 parts, one
  million properties; a change that would pass them is refused. A damaged or larger file is
  listed as unreadable and never written or removed. Written on its own thread through a
  synced temporary file and a rename. A window reads files changed by another window when it
  gets the keyboard, not while it has something waiting to be written.
- Times: a new event is kept on the computer's zone by name, so a repeat stays at its time
  across summer time. A time the clocks skip or repeat follows RFC 5545.
- A change to a repeating event asks "Only this one" or "All of them". Everything can be
  undone (34 changes, Ctrl+Z or the note), removing a calendar too, so nothing else asks;
  reading another window's changes forgets what could be undone.
- The line understands English only: days, times, lengths and repeats; the words used are
  tinted, and what is picked by hand stays when more is typed.
- Keys: Ctrl+N new event, Ctrl+1 to 4 the views, Ctrl+5 the year, Ctrl+T today, Ctrl+F
  search, Ctrl+B the sidebar, Ctrl+Z undo; arrows between events and days, Page Up and Page
  Down; on an event Enter, E, Delete, the Menu key, Alt+arrows to move it (a quarter of an
  hour, a day; in Month a day or a week) and Alt+Shift+Up and Down for its end.
- Event names, places, notes, searches and calendar names are never logged; no type holding
  them has a Debug output. The app logs nothing.
- Tests: dates, repeats and the store with properties and a fixed clock, in scratch folders;
  the window's behaviour, small sizes and goldens (tests/window.rs); in sash-wm the role, the
  start and the second start (tests/calendar.rs).
- Left out, for later steps (links and holidays: step 2, below): Nextcloud and work accounts,
  sharing and inviting, reminders, Open in Maps, writing to people. An alarm in a file is
  kept but never rings.
- Known limits: notes are edited on one line (Enter puts in a "↵"); a search shows at most 60
  past and 60 coming events; the pointer's shape does not change on an event's lower edge;
  two windows that change the same calendar at the same moment: the last one written wins.
- Not verified: the app on the real screen, started from the real dock.

## Calendar step 2, as built (owner, 2026-12-23): calendars by link, Danish holidays

- Add a calendar offers On this computer, By link and Danish holidays. No new setting:
  each is added by the user and removed at its own place; with no link nothing is ever
  fetched, and the thread is not started.
- Danish holidays (`holidays`): worked out from Easter by the Gregorian calendar's rule,
  for the years from 1900 on, offline. Easter is checked against 27 known years (the
  earliest and latest possible and the two special moons among them). The days: New
  Year's Day (Nytårsdag, 1 January), Maundy Thursday (Skærtorsdag, Easter - 3), Good
  Friday (Langfredag, - 2), Easter Sunday (Påskedag), Easter Monday (2. påskedag, + 1),
  Great Prayer Day (Store bededag, + 26, to 2023 only), Ascension Day (Kristi
  himmelfartsdag, + 39), Whit Sunday (Pinsedag, + 49), Whit Monday (2. pinsedag, + 50),
  Christmas Day (Juledag, 25 December), Second Day of Christmas (2. juledag, 26
  December). 1 May, 5 June, 24 and 31 December are no public holidays and are left out.
  Shown in English, the Danish name in the notes (a search finds both). The file holds
  only that they were added.
- Links (`link`): `https://` or `webcal://` (fetched over HTTPS); `http://` is refused with
  the reason. ureq and rustls as Software (no new crate in Cargo.lock): HTTPS at every
  redirect, at most 3, 20 s in all, 8 MiB, the agent `sash-calendar`, no cookies, ETag and
  Last-Modified sent back. On its own thread ("calendar-links"), which also parses.
- Fetched when added or given another address, when Calendar opens and after an Undo if
  the copy is older than an hour (PROPOSAL), and with Sync now. A window that stays open
  does not fetch by itself.
- The last good copy is in the calendar's own file (0600) with the address, the time and
  the server's marks (`X-SASH-LINK`, `-SYNCED`, `-ETAG`, `-MODIFIED`). A failed or damaged
  answer never replaces it. The states: syncing, up to date, no connection, the server has
  a problem, the link no longer works (401, 403, 404, 410), no calendar, too large, not
  secure. How the last fetch failed is not kept over a restart.
- The address may hold a secret: shown only in the calendar's editor, never logged, in no
  error and in no type with a Debug output. Only the server's name is shown elsewhere,
  and only until the calendar's own name comes.
- What comes is untrusted: `ical`'s caps, only events and time zones are taken, `X-SASH-*`
  lines in it say nothing. Repeats that would keep the window busy at every look (a count
  from long ago a thousand times over, events of years repeating daily) are refused as too
  large: at most 2 000 000 steps (PROPOSAL).
- Events of links and holidays are read only: no edit, delete, copy, drag or key changes
  them, none can be moved there, and new events never go there. Undo never takes a link
  back to older events; a removed link comes back with its last copy.
- Tests: a stand-in server on 127.0.0.1 behind a `cfg(test)` configuration (redirects to
  plain http refused, more than 3, caps, slow, cut and damaged answers, 304, the headers
  sent); the window's tests never start the thread. Goldens dark, light and small.
- Known limits: an event with no UID in a link is not shown; links are fetched one after
  another; one with a sign-in page works only with the name and password in its address.
- Not verified: a real link over HTTPS (every test's server is plain HTTP on this
  machine), and the look on the real screen.

## sash-dm, Sash's own display manager (owner, 2026-12-23), as built

Not run for real yet. How it works, the threat model, the owner's steps and what is
unverified: docs/sash-dm.md.

- The crate `sash-dm`: the program /usr/bin/sash-dm, and a library that holds only the
  format between it and the login screen. Its dependencies are libc and nix
  (tools/check-deps.sh holds it to that); libpam is linked by the program alone.
- Files: `lib.rs` (the format), `main.rs`, `daemon.rs` (the state machine, one thread),
  `host.rs` (signals, processes), `worker.rs` (one PAM transaction, one session),
  `system.rs` (the user switch), `cleanup.rs`, `pam.rs` (the FFI), `vt.rs`, `accounts.rs`, `sessions.rs`,
  `control.rs` (sash-dm and its workers), `tests/`.
- Messages are packets (SOCK_SEQPACKET), not a length-prefixed stream: a sash-greeter that
  dies cannot leave half of one behind for the next. A hello with a fresh number starts
  every sash-greeter over; replies carry the number.
- Numbers: 3 wrong passwords free, then 2 to 30 s, forgotten after a session starts or 10
  minutes; 20 attempts in 20 s; PAM may take 70 s for an answer; the login screen has 20 s
  to say hello (after its first picture) and 5 s to leave; 8 s from SIGTERM to SIGKILL for a
  session; 7 failures of the login screen in a row (showing nothing counts as 2; one that ran
  2 minutes starts over), with waits of 0.5, 1, 2, 4, 10 and 30 s; a session that fails
  within 15 s "didn't start"; systemd starts a crashed sash-dm after 10 s.
- `cleanup.rs`: before each login screen, no lingering, no process of its user, and a home of
  root's with only the last choices in it. For the uid of `sash-dm` between 1 and 999 only.
- An attempt dropped with nothing answered is killed, one with an answer is seen through:
  pam_faillock counts a missing answer as a wrong password, and picking between users would
  have locked them out.
- sash-shell: `dm.rs` in place of `greetd.rs`; sash-greeter sends the session's file name,
  leaves when sash-dm goes, and is not dumpable. serde_json is no longer a dependency of
  sash-shell.
- tools/install-sash.sh installs the service, the user, the folders and the PAM files, all
  under /usr/lib, and enables nothing.
- Every session is on a terminal of its own (7 to 12, then 13 to 62), never the login
  screen's: a program left running after logging out can get its session's terminal back from
  logind. Nobody's programs are killed at logout. docs/sash-dm.md, "Which terminal".
- Known limits: docs/sash-dm.md. The keyring opens with the login's password
  (data/pam.d/sash-dm; owner, 2026-12-23).

### Sash's own login screen: the compositor's side (owner, 2026-12-23), as built

The daemon (sash-dm) replaces greetd; this is what changed in sash-wm. Trust:
docs/trust.md, "The login screen".

- The contract: `sash-wm --greeter --backend drm` with one end of a socket pair open and
  `SASH_DM_FD=<n>`. sash-wm hands it to /usr/bin/sash-greeter only, on every start, under
  the same name and number. On DRM a missing or invalid descriptor is an error before the
  display is touched; nested, `--greeter` still starts with none, to look at it.
- sash-wm keeps a copy of its end until it exits (for a restart of sash-greeter), so the
  daemon sees end of file only once both are gone: it waits for sash-wm's exit, not for
  the socket. A restarted sash-greeter continues on the same socket, so what the one
  before left half-read or half-written is the daemon's to deal with.
- The daemon's end closing is noticed with no interest in the socket's data (a hang-up is
  always reported). sash-greeter has 2 s (PROPOSAL) to end by itself, then sash-wm stops
  anyway.
- The chosen user's settings (`greeter.rs`, the list in docs/trust.md): checked when they
  arrive, applied together after the event loop pass they came in, each group once (the
  layout and its variant as one keymap, the pointer keys as one change). Displays go
  through `apply_kept_displays`: every scale, orientation, place and the primary, then one
  layout and one configure per surface. No trial: nobody could press Keep, and another
  user brings the defaults back. An empty `monitor.<connector>.position` or
  `monitors.primary` means none chosen (the login screen only; Settings cannot send it).
  A layout that does not compile gives the system's, not the previous user's.
- Values are broadcast after they are applied, so a round trip right after setting them
  can end before the new values come.
- Several displays: a surface with no output is on the primary; the others take a surface
  each by their wl_output. The login screen has no sash_shell_output_v1: it finds the
  primary by comparing `monitors.primary` with wl_output's name, and is told of changes
  through the settings. A surface stays on its display when the primary changes.
- The end: when sash-greeter exits with 0, the DRM backend sets daylight back on the ramps
  and pauses the device before everything is dropped. Without that, each CRTC was turned
  off and then the state from before sash-wm (the text console) set again. Error exits,
  signals and the daemon going away do not do this.
- What is still seen: the login screen's last picture stays until sash-wm's process ends;
  then the kernel removes its buffers, which turns the display off, and it may show the
  text console for a moment once logind gives the VT back and nothing else holds the
  display; then the session's own first modeset (black, then its picture). Keeping the
  picture across the gap needs the daemon to hold the display's descriptor, or the
  kernel's CLOSEFB (6.8); neither is built.
- Tests: greeter::tests, tests::greeter, tests::trust. Not verified: anything on DRM (the
  hand-over, the ramps, how long the gap is, whether the console flashes) and a run under
  the real sash-dm.

## The login screen like the lock screen (owner, 2026-12-23), as built

The owner: "it should look identical, use the same widgets and stuff and use the keyboard
layout set in settings like it should be absolutely identical looking and in behavior".

- One screen, not two alike: `LockScreen` draws both, and what the shell did around it is
  shared now: `Shown::clock` (the time, day, epoch and offset from one read), `take` (what
  an input does: the wake rule, the media card's clicks, what to draw again), `set_preset`,
  `layout_label`, `login_look::theme_of`. The login screen's words for the hint and the
  power questions are gone.
- Shared by the shell (sash-shell/src/login_look.rs): `look` in the picture's folder, by
  its rules (docs/trust.md), 8 KiB at most, written on a thread of its own, atomically, the
  newest wins, 1 s after the settings changed (`LOOK_WAIT`: a tried scale arrives before
  `monitor.trial`) and not while a display is on trial. Only what is drawn or set: the
  preset without its picture, folder and notification choice; 16 plain settings and per
  display scale, transform and position (16 displays at most), and `monitors.primary`.
- The greeter (sash-shell/src/greeter/look.rs) reads it when it starts and when another
  person is chosen, makes the screen again when the clock's place, the date, the 24-hour
  form or the font's size differ (what is chosen, the pictures and the view kept), and asks
  sash-wm for the settings that differ, all of one person's together. The defaults are what
  sash-wm first said of each (a display's place and the main display: an empty value);
  only settings it said are asked for, so a display plugged in later gets its own then.
  Refusals are ignored.
- Several displays (greeter/displays.rs): the screen on the main display (`monitors.primary`
  against wl_output's name: `OutputInfo::connector` now has it for apps that are not the
  shell), the lock screen's clock view on the others. sash-wm does not tell the greeter
  which display is active: the pointer over a clock takes the screen there, with its view
  and what is typed; keys go to it from any surface. Until someone uses it, it follows the
  main display. Its display gone, another takes it over.
- Behaviour: it opens on the lock screen's first view; the waking key is not typed and does
  not repeat; 15 s idle, held off while a password is checked; a refusal shows PAM's first
  words since the answer, else the lock screen's own message; back from sleep it shows the password view
  (logind's signal, on the greeter's own watch). Wi-Fi in the status row comes from
  NetworkManager's state, read at the start, on waking it and each minute (its D-Bus policy
  lets any user read it: from its documentation, not tried as the greeter's user).
- The person and session pills show only with a choice (or none at all: they say so).
- Leaving: 233 ms off the top with the lock screen's curve (`sash_ui::anim::lock_ease`),
  then exit 0, so the session starts that much later; at once with Animations off.
- Tests: tests/login_like_lock.rs draws both for 6 presets (every clock place, date on and
  off, calendar, world clock, an old row, music, 12-hour, large text; no picture, a
  picture, blurred, a colour) at scales 1 and 2 in the first view, the password view and
  with a message, the look going through the real file: no pixel may differ. Unit tests for
  the file (bad values one by one, links, other owners, sizes), the settings asked for and
  set back, the displays, waking and idle, PAM's words, the pills and leaving.
- Still different from the lock screen, by nature: no sound glyph, notifications or player;
  no session behind it, so nothing shows under it as it leaves and it does not drop in when
  it starts; a second monitor's screen follows the pointer only (the lock screen also the
  keyboard's display); the picture is decoded when it is first drawn, not in advance; a
  picture kept as drawn (blurred, a colour) is scaled to cover a display of another size.
- Not verified: a real login, the real NetworkManager, AccountsService and logind as the
  greeter's user, and several real displays.

## A shorter start on the hardware (owner, 2026-12-23), as built

The owner, after the first login with sash-dm: a smaller transition from the login screen
to the desktop. Measured there, from the desktop's sash-wm main: first frame's modeset
about 0.6 s, sash-shell started at 0.64 s; 160 ms from the login screen's end to its
process being gone.

- The shell (in greeter mode sash-greeter) is started before the GPU is set up. Its
  requests wait until the event loop runs, when every global exists; the settings are
  loaded after the outputs, as before. If the backend does not start, the program is ended
  by its pidfd (SIGTERM, SIGKILL after 500 ms) and reaped. Nested: the old order.
- takeover.rs: with one display on our CRTC and connector and nothing else on (but our
  primary plane, and the CRTC's cursor and overlay planes, which the first frame
  replaces), no variable refresh, colour matrix, degamma, HDR, other colour space or bad
  link, `reset_state` is left out: one modeset when another mode runs; a page flip when
  ours runs already, on DisplayPort only and if a test commit without a modeset passes.
  Elsewhere (HDMI) the kernel does not tell a link that needs its modeset, so our own mode
  is reset too until hardware has shown that a flip is safe (but for the handover, below).
  Everything else is reset as
  before; the reset does not clear the colour matrix, degamma, HDR or colour space, so what
  they do is as it was. A display that goes and comes back before the first frame is reset.
  If the first frame then fails, or its flip does not come in 2 s, the reset is done and
  the frame drawn again at once, before the renderer recovery counts anything.
- startup.rs: that first frame waits until the shell's background and every other surface
  it has made have a picture, at most 500 ms (PROPOSAL). No frame callback, gamma ramp,
  lock confirmation or watchdog meanwhile. After a reset nothing waits.
- The input devices (about 360 ms, the event loop stands still) are opened after the first
  frame with the shell's picture, at the latest 500 ms after the start; the login screen's
  before it is served, so no letter of a password typed at its first picture is lost. A
  paused session opens them after its resume. A failure ends sash-wm with its message and
  the console restored. Until then no key works, the VT switch neither.
- The login screen's sash-wm ends with `_exit` once the display is given up.
- The log has `start-up` lines with the time since main: GPU ready, display checked,
  backend ready, the shell has drawn, first frame committed, first frame on the display,
  input devices open; and "the display's mode at start" (found, wanted) and "taking the display over" (how, why).
- The startup apps start once the shell runs (its first answer from sash-wm), so a start
  that fails leaves none of them behind.
- The shell's first wallpaper at login (SASH_LOGIN only) waits for the chosen picture:
  its surfaces, on every monitor, are made once it is decoded, at the latest after 377 ms
  (PROPOSAL; sash-wm's 500 ms less the time to draw), then with the stand-in. A picture
  that does not load ends the wait at once; none chosen, a restarted shell and the lock
  screen never wait. Decoding starts, at every shell start, when the settings arrive: they
  tell the main display's size and scale before any surface has one. Measured (release,
  made-up pictures, file cached, to 3440x1440, median of 15): 3440x1440 JPEG 30 ms, PNG
  49; 3840x2160 144 and 176 (scaling is most of it); 6000x4000 177 and 269.
- Known limits: a monitor of another size than the main one shows the stand-in, as before;
  a picture slower than the wait too, until it is ready; when the display had to be reset,
  the first frame may come before the wallpaper; the gamma ramp comes with the second
  frame, as before.
- Tests: takeover, startup, tests/start_up.rs, tests/first_wallpaper.rs. Not verified:
  everything on a real display.

## The handover from the login screen (owner, 2026-12-23), sash-wm's side as built

The login screen stays in front until the desktop's first frame, so that the monitor never
loses its signal and the text console never shows. sash-dm's side: docs/sash-dm.md.

- The desktop (handover.rs). SASH_DM_HANDOVER names the write end of a pipe: taken as
  main's first steps, checked (a number above 2, open, a pipe, write-only), close-on-exec,
  non-blocking, the variable removed. Anything else, greeter mode and a nested run: ignored.
  `R` and `S` are written once each, in this order; a closed reader changes nothing.
- Its start with its session not in front (drm/waiting.rs): GPU, renderer, outputs (at the
  mode tried first), shell and wallpaper; no heads, so no frame, watchdog, recovery, ramp or
  input device. READY once the shell has drawn, at the latest 1 s after the event loop runs
  (PROPOSAL). It then waits with no timer, for ever if need be. On the activation it asks
  every 4 ms whether it is DRM master (systemd sends the session's state before it resumes
  the devices), for at most 3 s (PROPOSAL), then ends with an error; then test commits,
  heads, first frame, SHOWN at its flip. Master lost again meanwhile: it waits again. Already in front at the start: as always, both bytes still sent. No EGL
  or GBM while the login screen is in front (whether NVIDIA's driver gives them to a
  session that is not in front is not verified): it waits for its session for as long as it
  takes (or until SIGTERM, SIGINT or SIGHUP), says READY only then, and starts as before the
  handover, input devices first. The event loop does not run meanwhile.
- The way out (drm/guard.rs): a terminal in graphics mode has its own keyboard off, so no key
  works before the input devices are open. They are opened at the activation itself, before
  the display is asked for (about a third of a second, under the login screen's picture;
  logind counts the session as active before it says so, so they open live), and follow the
  session while it waits. A thread that needs no event loop and no logind watches
  /sys/class/tty/tty0/active and ends the process (exit 1) once our terminal was in front for
  8 s (PROPOSAL; plus 0.2 s for the log) without them open and the event loop having gone
  round after its first 0.5 s with the display. Another terminal in front stops the count.
  Not covered: a process stuck in the kernel, a hang later on, a seat with no keyboard, a
  start with no XDG_VTNR (a warning in the log).
- Taking the display (drm/taking.rs): if it fails as planned while it is ours, the displays
  are looked at again and it starts with the reset, once; then sash-wm ends with an error.
- Nothing the state does while the display is taken calls back into the backend (read through
  every hook: night light, brightness, mode, screen power, input settings, buffer import,
  leaving; a test holds it busy). A call that did would be left out with an error in the log,
  not a panic.
- Taking over (drm/takeover.rs): on a connector that does not tell a bad link (HDMI) our
  running mode is now flipped to if, before the switch (at READY) and after it, our CRTC and
  connector alone were on at exactly our mode with nothing left over, and our primary plane
  shows the same framebuffer both times (nobody set a mode or drew in between), and the test
  commit without a modeset passes. Else the reset, as before. The first flip refused, or not
  there after 500 ms (PROPOSAL): the reset, once.
- The login screen (greeter.rs). With SASH_DM_STAY=1 its sash-wm stays after sash-greeter's
  exit with 0: that is reaped first, then its copies of the daemon's socket are closed
  (sash-dm sees the hang-up and finds sash-wm alone: greeter mode starts nothing else), every
  client is cut off and none taken, nothing is drawn, only the VT switch keys work. SIGTERM
  ends it: with the display still its own as before (daylight, exit), else nothing is
  committed. By itself after 13 s (PROPOSAL), or when a display comes or goes while it is in
  front. Losing the terminal it puts nothing back and never takes the display again.
  sash-greeter does not rise off the top then: that left an empty screen up (it fades to
  the clock, and the desktop lets that rise: next section). Its last picture
  is kept from the moment its surfaces are gone, also while a crashed one is started again.
- Read in the sources: libseat 0.9.3 opens devices of an inactive session, and ignores that
  logind says they are paused; logind takes DRM master from the old session before the kernel
  switches; NVIDIA 620.85.02 turns the outputs off when master is dropped only without its
  framebuffer console (nvidia-drm fbdev=0; it is 1 here); the kernel turns a CRTC off when
  the program whose framebuffer it shows closes the device, so the login screen must live
  until our first frame; logind puts a terminal in graphics mode when its session's
  compositor takes control of it, not before.
- Known limits: the desktop's ramp comes with its first flip, so a night light or software
  brightness unlike the login screen's changes one frame late; the pointer jumps to where the
  desktop puts it; several displays are reset as before; a login screen that is to stay does
  not rise for other desktops' sessions, and its last view stays as it was there.
- Tests: handover.rs, drm/waiting.rs, takeover.rs, taking.rs (with a stand-in device),
  guard.rs, session.rs, tests/handover.rs, tests/handover_input.rs. Not verified: everything
  on a real display, with a real logind and the NVIDIA driver; drm/mod.rs, which carries the
  decisions out on the device, has no test of its own.

## The login screen rises off the desktop (owner, 2026-12-25), as built

- Nothing passes from the login screen to the session. Both end and start on the lock
  screen's `LockScreen::clock_view` (picture, date, time: what the other displays show
  already), made by the same code from the same files, so the two are the same pixels
  (sash-shell/tests/login_to_desktop.rs: none may differ, at scales 1, 1.5 and 2).
- The login screen: "The login screen stays until the desktop is ready", below.
- The shell (shell/arrival.rs): SASH_ARRIVAL=1 on the login's start. It reads the user's
  shared look and picture before it shares anything itself, decodes the picture on a thread at
  the main display's size, and makes one overlay surface named "arrival" per display. No
  picture within 377 ms, or the display's size unknown: it makes one and takes it back
  undrawn, which tells sash-wm to wait no longer. It keeps nothing once they are closed.
- sash-wm (arrival.rs): the namespace is taken only from the shell, only after a start with
  SASH_DM_HANDOVER and until the first page flip, not with animations off or on a locked
  session; else the surface is closed at once. It is never hit, never has the keyboard and
  is in no screenshot. The first frame waits for it within the caps for the wallpaper and
  dock (1 s to READY). That frame keeps its textures; at the flip the shell's surfaces are
  closed, so nothing of the shell's can hold it up. It rises by `ghosts::lock_lift` (the
  lock's 233 ms and curve) once every display has flipped and the desktop under it is drawn,
  at the latest 377 ms after the first flip (PROPOSAL). A late frame moves it by 34 ms at
  most (PROPOSAL), so none is skipped. Gone 987 ms after it showed (PROPOSAL), or after 2 s
  if no flip is ever reported (PROPOSAL).
- Someone who went to another console first and comes to the desktop more than 3 s
  (PROPOSAL) after READY gets none. sash-dm overlaps also when they went there while the
  login screen fades (it asked for the login screen's terminal in front before, and took
  them away from their console): they stay there, as when they go a moment later.
- Found with it: a frame was given to the display before it was finished where the kernel
  has no fence to wait for (`needs_sync`: software drawing, NVIDIA before 560.35.3); in the
  guest half-drawn first frames were seen. sash-wm now waits for the drawing there.
- A lock request ends it before the lock begins: `ext-session-lock` and `locked` are untouched.
- Known limits: if the user changed their look since their shell last shared it, both still
  show the shared one. If the minute turns while the desktop starts, the clock in the picture
  turns with it. If the first frame cannot be taken as planned and the display is reset, the
  monitor is black for that time as before, then the picture shows and rises.
- Time, in the guest (8 logins each, medians, software drawing), before and after: password
  accepted to the session's start 87 and 259 ms (the fade); sash-wm's start to the first
  frame 221 and 249 ms; in all 328 and 539 ms, the login screen's picture showing all along.
- Tests: arrival.rs, tests/arrival.rs (`gpu_arrival` draws it, two displays, three scales),
  greeter/last.rs, greeter/tests.rs, tests/login_to_desktop.rs, and `the_slide` in
  tools/vm/login.py, in the guest's own pictures.

## The login screen stays until the desktop is ready (owner, 2026-12-25), as built

- The owner, after trying the slide: the right password cleared the screen, and the clock and
  the wallpaper stood alone "like 3 sec" before the slide.
- Where the time went, from the journal of the owner's three tries (ms after "a login was
  accepted"; HDMI, NVIDIA, no mode change):

  | | 5120x1440 | 3440x1440 | 3440x1440 |
  | --- | --- | --- | --- |
  | sash-greeter faded and gone | 185 | 192 | 201 |
  | the PAM session open | 246 | 255 | 285 |
  | the desktop's sash-wm started | 266 | 275 | 305 |
  | it is ready (`R`), sash-dm switches | 688 | 596 | 628 |
  | its session is in front | 769 | 682 | 705 |
  | the input devices open (264, 203, 197 of it) | 1034 | 885 | 902 |
  | the first frame shows | 1055 | 992 | 920 |

  After it the picture stood at most 377 ms and rose in 233 (not logged then), with a probe of
  the connector, about 190 ms of nothing drawn, in the middle. The logs account for about 2 s
  at most, not 3.
- The fade comes last: greeter/last.rs draws the clock view on a surface of its own
  ("login-last", the top layer) under the login screen's and ends when two frames were shown
  since. sash-wm (farewell.rs) keeps the textures of both as it draws them, and mixes them when
  sash-dm says so, over what is on the display already: 144 ms, the last frame the clock view's
  own pixels. Then it hangs up, which is what sash-dm waits for (docs/sash-dm.md, "The
  overlap"). Nothing to fade (another desktop, Animations off, a sash-greeter of before), or
  the terminal not in front any more: the socket hangs up at once.
- The display is still handed over without going off (takeover.rs): on HDMI, where no link says
  that it is bad, that asked for the very picture seen at READY, which the fade now replaces.
  Another one is as good for 987 ms (PROPOSAL), with our mode on our path both times. Found in
  the guest, where 2 of 11 displays went off for a moment.
- The input devices of a desktop that starts behind the login screen are opened once the
  picture has risen, at the latest 500 ms after the display is taken; not before the display
  is even asked for, as until now. If the display is refused, they are opened 233 ms after the
  session came to the front (PROPOSAL). Until then no key does anything, the VT switch neither;
  what is typed in that time is lost, as it was before while they were being opened.
- No probe of a connector while the picture stands or rises: it runs right after.
- sash-greeter's remembered choices are no longer synced to the disk: in the test guest, on a
  busy disk, that held a login up for 1.3 s once and for more than 5 s once.
- While a password is checked nothing has the focus, on the lock screen too: it went to the
  next pill, whose ring then showed for as long as the login screen stays (seen in the guest).
- The journal now says when the picture shows, rises (and how long it stood) and is gone, and
  on the login screen when it starts and ends its fade.
- Tests: farewell.rs and tests/farewell.rs (`gpu_farewell` draws it at three scales),
  greeter/tests.rs, tests/login_to_desktop.rs, waiting.rs, sash-dm's tests/overlap.rs, and
  `the_slide` in tools/vm/login.py.

## The login that could not start (owner's try, 2026-12-24), as fixed

- "No terminal is free": VT_DISALLOCATE answers EBUSY also for a terminal the kernel never
  made, as long as nothing is selected in any console (`vc_is_sel` compares two null
  pointers; Linux 6.12 and 7.3, vt_ioctl.c). After a start only 1 to 6, the login screen's and
  63 are made. sash-dm now looks after EBUSY whether /sys/class/vc has the terminal
  (docs/sash-dm.md, "Which terminal"). Why there is none is logged: counts, number, step,
  errno.
- The stand-in instead of the owner's picture: sash-wm's tests start the real sash-shell,
  which shared its empty settings into /var/lib/sash/greeter over the owner's. Only the shell
  of a session sash-wm runs shares now; the login screen logs why it shows no picture.
- The tests that start real programs do so sealed (tests/sealed.rs: user, mount and network
  namespaces; read-only but for the scratch folder; nothing is started when that fails). A run
  of every test program of the workspace with decoys for the buses and PipeWire, an overlay
  over the home folder and a scratch /var/lib/sash (2026-12-25) found two more: the
  notification sound was really played (now only main.rs has the player, `with_sounds`), and
  the portal's test reached the system bus. Run again after both were fixed: no connection to
  the decoys and nothing in /var/lib/sash; what is left in the home folder are caches of
  cargo, GStreamer and the graphics driver. (Two tests fail in that view only, because root's
  files look like nobody's there. Ignored tests were not run.)
- Programs started by path (2026-12-25): the same run with stand-ins laid over systemctl,
  systemd-inhibit, loginctl, pw-play, wpctl, flatpak, pkexec, df, find, nvidia-smi, sudo, the
  terminals and Sash's own programs. No test started one to act on the computer (only a login
  shell's /etc/profile, and Settings' own find on a scratch folder). Three could have, and no
  longer can: the login screen had systemctl unless a test replaced it, Keep awake started
  systemd-inhibit in any shell, and sash-wm in tests found the installed programs. Now the two
  main files give the first two, and `programs::find` finds nothing in tests, so nine tests
  that were skipped where Sash is installed run there too.
- Both passed every test, because the tests' host was made up. New: tools/vm/login.py runs
  the real sash-dm in the test guest, and tools/check-terminals.sh tries the terminals of the
  owner's own kernel (docs/sash-dm.md, "Tests").

## The dock, redesigned (design 76, owner, 2026-12-23), as built

- Values: docs/design.md, "DOCK" and "SHARED PANEL AND MENU LOOK" (sash-shell/src/look.rs,
  `sash_theme::Glass`). Code: sash-shell/src/dock.rs (the bar), menu/dock.rs (its menus and
  window cards), shell/dock_menus.rs (what they list and do), shell/dock_input.rs (resting,
  the wheel, dropped files, mod+T, counts).
- New setting on the closed list: `dock.workspaces` (on, off; default on), in the dock's
  own menu and Settings > Desktop and dock. New key: mod+T.
- sash_shell_v1 version 27 (the shell only): `show_desktop` (what mod+D does; nothing while
  locked or while a tile is dragged); `focus_dock` (mod+T: the display's number; the shell
  answers by asking on_demand for that dock within a second, once; never while locked, on
  the login screen or while a question has the keyboard); a set_menu_preview
  picture in a place over 55 high gets corners of 8. No window's pixels reach the shell.
- A dock takes no keyboard unless mod+T asked: a click on it leaves the keyboard with the
  window. While it has the keyboard the window it goes back to still counts as in front.
- Menus, cards and panels opening (120 ms) are drawn by sash-wm (ghosts.rs, `Opening`).
- sash-ui: a group inside a group is one item of the outer one for the arrows; popups of
  popups; a wheel or drop on a layer surface as before.
- Files dropped on an app: the paths go to that app alone, in its start or through
  sash-wm's open requests; never logged. Files' places and the Trash count are read on a
  worker thread when the menu opens.
- One panel or menu at a time: a press on the dock closes the panel that is open and goes on;
  mod+T closes the shell's own panel, menu or launcher (what has a dismiss grab) and goes to
  the dock; it does nothing while a question has the keyboard. Tested at every side
  (tests/dock_use.rs).
- Not drawn: the design's shadows (the surfaces have no room for them).
- Known limits: the count needs a notification that names its app and category; "Ctrl+N"
  only beside the Text Editor; a side dock's marks are beside the icon.

## The launcher of design 78 (owner, 2026-12-23), as built

- docs/design.md, "LAUNCHER" and "ACCOUNT MENU". Code: sash-shell/src/launcher.rs and
  launcher/ (view, keys, drag, search, find, sums, arrangement, usage, forget,
  settings_list, held), sash-shell/src/shell/launch.rs, menu.rs. Tests: tests/launcher.rs.
- Its pins are its own. Until the first change there it shows the dock's pins (with no file);
  after that `~/.local/state/sash/launcher` (0600, through the state writer) holds the order
  and the folders. A folder's name is the user's text on disk. The dock's `pinned` file is
  never changed by it.
- `~/.local/state/sash/apps-seen` (0600): app ids, when each was first seen (for "New"; the
  apps of the first run are never new) and how often each was started from the shell.
- Either file broken (not text, too long): kept as `<name>.old` (0600, one copy) before the
  first write; one that cannot be read is not written that session. Lines of a kind not
  known are written back.
- Search order: the name's start, other parts of the name, the generic name and keywords;
  within one, the most started, then the last started. "fi" still gives Files first.
- Files are found by name only on a worker thread: under the home folder, no hidden folders,
  no links, one filesystem, at most 1.5 s, 8 folders deep and 233 000 entries; the next key
  stops it. "Look in every folder" (only when pressed) takes hidden folders and the mounted
  drives too: 21 s, 21 deep, 3 000 000 entries. No index; nothing is logged or kept.
- Sums use sash-calculator's engine. A currency only from the rates the Calculator saved,
  with their date, while `calculator.online` is on; the launcher never fetches.
- The store: the catalogue already on the computer, read on the same worker when nothing else
  is found, forgotten when the launcher closes. "Search the web" opens the default browser at
  one address (`WEB_SEARCH`, a PROPOSAL) and only when pressed.
- Remove shows for the user's own Flatpak apps only and asks in the footer.
- A setting found opens Settings at its page: the shell sends `settings.page` with one name
  of a fixed list (sash-wm `settings::PAGES`, the launcher's `settings_list` and Settings'
  `Page::key` are the same, tested). The store's row opens Software at that app's page
  through sash_software_v1's `open`, now the shell's too. Both are refused while locked
  (docs/trust.md; tests: settings_page, software_open).
- The shell's other ways into Settings (2026-12-25): "Network settings" and "Bluetooth
  settings" under quick settings' lists open those pages, and the desktop's Wallpaper row
  opens Appearance scrolled to its wallpaper (`settings.page` takes `wallpaper` for that).
  "All settings", and Settings started as an app, open it where it was. A page asked for
  shows itself at its top, not its sub-page or what it shows in its place, with the keyboard
  on its row; a dialog open on that page stays with what is typed in it, one on another
  page closes with its page. Tests: sash-wm settings_buttons, sash-settings look and network.
- The browser the web row names comes from the mimeapps.list files, read on the worker each
  time the launcher opens; until they are read it is the one known from last time.
- The default apps and the system's file types are read on that worker too; a file pressed
  in the milliseconds before they are here waits for them. The recent files at opening are
  still read on the main loop: the panel's height needs them (known limit).
- Known limits: a setting found opens its page, not the row itself. No Guest. The question
  before a restart cannot name unsaved files. The recent files and the apps that open them
  are still read on the main loop as it opens, as before.

### Quick settings (design 80), the clock panel and pop-ups (design 81), as built

- `popover/{quick,lists,clock_panel,glyphs}.rs`, `notifications/banner.rs`, `events.rs`.
- The clock panel reads Calendar's store on the "sash-events" thread, only while it is
  open; nothing is written, names are client text.
- `calendar.day` (sash_settings_v1, shell only, a checked date) is relayed to Calendar
  only, kept at most 13 s while it starts, never stored, refused while locked. No protocol
  version changed.
- The battery (`shell/low_battery.rs`): at 5% while discharging one important
  notification; at 2%, read again at least 4 s later, the session locks and sleeps, once
  per discharge, only when sash-wm runs the session. Ready again after a level above 5%
  or 144 s of charging (PROPOSAL); not when the shell never saw the level above 2%, a
  charger is online, a level is unknown, or the battery is a peripheral's (its scope, or
  its place under USB or an input device) or a UPS's.
- A `value` notification's second body line shows under its bar. Clear leaves important
  notifications.
- Known limits: brightness moves in steps of 5 also with Shift; Files sends no copy
  progress; the spinner stands still.

### The edge of the glass (owner, 2026-12-24), as built

- Values and shapes: docs/design.md, "THE EDGE OF THE GLASS"; `Theme::glass_edge` has them.
- Inside the panel: `Canvas::glass_edge` (sash-ui), one function for `Ui::draw`, the
  screenshot tool, the toasts, the indicator, the switchers and Identify. The highlight is
  the rounded shape less itself one hairline lower, so it is in the ring's own top row and
  follows the corners.
- Outside it: `sash-wm/src/glass_shadow.rs`, one shader element right under the panel's
  surface and above its blur, from the panel's blur region, cut out under the panel.
  sash_blur_v1 version 2 has `set_shadow`, obeyed from the shell only.
- Why sash-wm and not room in the surfaces: a shadow of 21 and 55 needs 34 to 76 px more on
  each side, which would change every panel's size, margins, reserved zone, input region,
  popup placement and memory. The compositor needs none of that, and the shadow follows a
  popup, a fade, the dock's slide and the scale by itself.
- The element and its commit stay the same while nothing changes, so a still panel costs no
  frame and no damage.
- Toasts and the screenshot tool's bar draw the same outer edge themselves
  (`canvas::OuterEdge`) and never ask sash-wm, so no shadow is drawn twice.
- Changed looks beside the dock, panels and menus: light menus' inner edge was black 10%;
  the light indicator's, switchers', Identify's and toasts' was white 38%; light toasts'
  shadows were 14% and 10%; toasts' outer line was 8%.
- Cost, whole frames with the dock, a panel and a menu over ten windows (release, headless
  GPU, `gpu_glass_shadow_cost`, two runs of 300 each), without and with what is outside the
  edge: at 3440x1440 p50 0.92 to 0.96 ms and 0.96 ms, p95 2.34 and 2.36 to 2.39 ms; at
  5120x1440 p50 0.99 and 1.03 ms, p95 2.37 and 2.42 to 2.43 ms.
- Tests: sash-ui/tests/glass_edge.rs (top row, sides, corner, worked out by hand),
  sash-wm/src/tests/glass_shadow.rs (who may ask; the shader against the CSS's sums on the
  light page, with `--ignored`). `gpu_capture_glass` makes the before and after pictures.
  In a test the light theme is `state.appearance`; `settings.values.appearance` alone does
  not change what sash-wm draws.
- Known limits: a menu's shadow falls on the dock under it; it stops at its own
  display's edge; the indicator's and Identify's come at once and go as they start to
  fade out.

## Keep the desktop smooth (owner, 2026-12-23), as built

- What it is for: a local AI model filled the memory and the shell stood still (one main
  loop turn of 252 s, 0 frames in it). Everything Sash started ran in the login session's
  own control group beside sash-wm and sash-shell, so the kernel took their memory as
  readily as the model's.
- The setting `session.keep_smooth` (on, off; default on; only Settings sets it), in
  Settings > Desktop and dock > Windows. Applied by the shell, only when sash-wm runs the
  session: never nested, never on the login screen, never in tests.
- **Apps in groups of their own** (sash-ui/src/scope.rs). An app is started on a thread and
  held between fork and exec until the user's systemd has put it into a transient scope,
  `sash-app-<random>.scope` in `sashapps.slice`, at most 250 ms (PROPOSAL); then it runs
  where it is. If one wait ran out, the next apps are asked for as well but do not wait until
  systemd answers again; they are moved while they run.
  A failed start is one line on stderr, as before; the caller no longer learns of it. Apps
  get the normal priority (Sash's own may be raised by ananicy). The scope's name must not
  start with `app-`: xdg-desktop-portal would take an app id from it.
- **The limit** (sash-shell/src/system/reserve.rs): MemoryHigh on `sashapps.slice`, the
  memory less a tenth, at most 3 GiB less (PROPOSAL). It slows apps down past that and
  closes nothing. A small process, `sash-shell --hold-reserve`, holds it and takes it away
  when its input closes: switched off, the shell ended or crashed. One at a time (a lock in
  the runtime folder). It sleeps until the kernel says the limit was reached. One that
  ends by itself is undone by the shell and started again after 1, 2, 4, 8 and 16 s, then no
  more until the switch or the next login (PROPOSAL). When the limit is first set it logs its
  size and what is used outside the apps' slice, in MiB.
- **A late systemd** (likely just when memory is short) changes nothing: only the holder's own
  thread asks it, no answer keeps the limit and is asked again (100 ms, doubling to 10 s), and
  the swap is looked at meanwhile. Lifting goes to the kernel's own file first. Only
  "systemd-oomd watches the apps" ends the limit. The shell never waits for systemd either.
- **Nothing makes systemd-oomd close an app it leaves alone today** (owner: later). It picks
  among the groups below one it watches; today's apps are below none. app.slice is not
  used because distributions have it watched (CachyOS has a generator that does so for every
  user slice; Debian's systemd-oomd package has the whole user manager watched), and
  `ManagedOOMPreference=omit` does not protect a user's group from the swap rule. So before
  every start: `user@UID.service`, `user-UID.slice`, `user.slice` and `-.slice` of the system must not be
  watched, else no groups and no limit; the user manager's `-.slice` and `sashapps.slice`
  are set to "auto" at run time and read back, unless a later file or a rule would win.
  What `-.slice` said is noted in the runtime folder (sash-reserve.before) and put back once
  the switch is off and no `sash-app-*.scope` is left (looked at every 60 s, PROPOSAL).
  The limit pushes apps' memory into swap earlier, and systemd-oomd acts when memory and
  swap are both over 90%: so it is lifted while the free swap is at what systemd-oomd leaves
  plus a twentieth or 1 GiB, and set again with a twentieth more. With no swap
  systemd-oomd's rule never applies, but what apps have written can go nowhere and all of them
  would crawl at the limit: there it is lifted when their anonymous and shared memory is
  in its last twentieth, and set again once it was a tenth below at 3 looks 2 s apart
  (PROPOSAL). An app's OOM score is not raised: +200 is a fifth of all memory and swap, so small
  apps would be ended before the big program outside, and more of them.
- **sash-wm's own starts** (sash-wm/src/launch.rs, sash_shell_v1 version 28): Files,
  Settings, the file dialog, the recovery terminal and the rest start on a thread too;
  sash-wm waits for the fork only. The shell says `place_apps` (1, or 2 while systemd is slow);
  then each app's pidfd goes to it (`app_started`) and the app waits to be moved, as above
  (with 2 it does not wait). sash-wm speaks no D-Bus. A
  descriptor meant for one program loses close-on-exec only in that program's own child:
  other threads fork too. The shell, the login screen and the screen reader stay as they were.
- **Graphics**: the DRM backend asks for a context with a high priority (at the start and
  after a lost context) and takes one as before when refused; what it got is logged. Not
  part of the switch.
- **Root files** (tools/install-sash.sh; docs/sash-dm.md): 256 MB of the session never taken
  back, 512 MB only at the last. Without them everything above still works.
- **The logs**: the shell's stall lines say the time outside every phase, how many phases of
  which kind there were and the major page faults; sash-wm logs a turn over 100 ms
  (PROPOSAL; at most one a second) with its clients', input's, frames' and other time.
- **The load test**: tools/measure/smooth.sh (a stand-in desktop and a memory hog in a slice
  of their own with hard limits). It reports the least that was left for the stand-in, and
  what the real limit leaves on this computer now. With the owner's word only. Tried once
  (2026-12-25, one short run): stopped by hand while it was still writing its 6 GiB file, because the
  owner's session was waiting for the disk (full, avg10: 36%). No arm ran, so there is no
  result: nothing measured says yet that the reserve helps. The script watched memory only
  (0.00 all along); it now stops for the session's disk too. On the drive the session lives
  on it would most likely stop again: the arms read that file without a pause.
- **What the tenth leaves** (the same day, 5 minutes after a start, no Flatpak app open, an
  estimate from the groups' figures): about 1.4 GiB of the 3 GiB is used by the kernel, the
  graphics driver, the services and Sash itself, so about 1.6 GiB is over. Flatpak apps
  and a long day come out of that.
- Known limits:
  - The size (owner: the memory less a tenth) is not what is left for Sash: everything
    outside the apps' slice shares it, the kernel, the system's and the user's services and
    Flatpak apps too. When those use more than the tenth, nothing is left over. The log and
    the load test give the figures for choosing again.
  - Flatpak apps move themselves to app.slice, as before, so the limit does not cover them;
    nor background services and other programs started by D-Bus or systemd. The Settings row
    says so.
  - Near a full swap, or without swap near the limit, there is no limit: then it is as before.
  - An app that did not wait may have started programs before it was moved; they stay beside
    Sash.
  - A program left running on purpose after logging out (tmux started from a terminal) now
    ends with the user manager, about 10 s after the last logout. The way out is lingering
    (`loginctl enable-linger`), which keeps the user manager.
  - `-.slice` stays "auto" while the switch is on or an app started with it runs, also over a
    restart of the shell; `sashapps.slice`, which is Sash's own, until the last logout. With
    it, slices of the user's without words of their own are not watched either; app.slice on
    CachyOS has its own.
  - Between a crash of the holder and
    the shell's clean-up the limit stands a moment longer; if both are killed at the same
    instant it stands until the shell starts again with the switch on, or the last logout.
- Tests: sash-ui/tests/scope.rs, sash-shell/src/system/reserve/tests.rs (a stand-in systemd
  on private buses, scratch files for /proc and /sys), sash-wm's launch.rs, stall.rs and
  tests/smooth.rs. Only a program's main.rs names the real systemd (a test reads the
  sources for it), and the real shell in sash-wm's tests is sealed off with its holder
  (tests/sealed.rs: no bus, the control groups read only).
- With a real systemd: `the_reserve` in tools/vm/login.py (the test guest, Debian 13,
  systemd 257, no swap, no systemd-oomd): the login screen has no holder and no group; after a
  login the limit is the memory less a tenth, a startup app and a terminal of sash-wm's
  have scopes of their own, Sash is in the session with its kept memory; after logging out
  holder, limit and groups are gone; switched off, nothing of it is there.
- With the login: the shell starts before the graphics card is set up, but asks for nothing
  before sash-wm serves it, and sash-wm waits for no part of this. The time to the first
  frame in the guest, without and with the reserve: the first login after a start 603 and
  620 ms (medians of 8 runs each; 572 to 662 and 588 to 669), a second login 240 and
  228 ms (4 each). No difference beyond the runs' own spread.
- Not verified: systemd-oomd running beside it, a full memory (the load test), the
  graphics card's priority, swap, systemd 262 (the owner's).

## One window bar for every app (owner, 2026-12-25; design 89), as built

- Values: docs/design.md, "WINDOW BAR". Step 1: the shared part and Calendar; the other apps
  follow one by one and keep their rows until then.
- `protocols/sash-window-bar-v1.xml` (version 1): offered only to the apps sash-wm started
  itself (their connection's role); not to the shell, the file dialog or any other client.
  The app's surface then starts at the top of the bar: sash-wm draws the bar's tone behind it and the three buttons over it,
  hit-tests the buttons itself whatever the app says, and sends the app only the presses on
  the rectangles it named (`set_items`, at most 64). `buttons(width)` comes with the configure
  it belongs to, so the size, the states and the row change in one batch.
- `Decoration` has `row` (the app fills the bar) beside `bar`: the client's rectangle holds the
  bar's rows then. Everything else (gaps, snap, maximise, coverage) works on outer rectangles
  as before.
- sash_shell_v1 version 29: `window_menu` (a window's identifier, its display, the place and
  what its rows can do), `set_maximized`, `set_on_top`. The shell draws the menu on an overlay
  surface with the dismiss grab. Never while locked. The keybind is mod+W (Alt+Space would
  clash in a nested session). A client's `show_window_menu` works for the button press it still
  holds, its `set_minimized` for the focused window.
- Keep on top is a flag per window in the floating stacking, for the session: raising keeps the
  windows with it above those without; dialogs follow their parent.
- sash-ui: `window_bar` (the widget; its header says how an app uses it), `WindowSpec::fills_bar`,
  `Event::WindowLook`'s `bar_buttons`, `Ctl::set_bar_items`, `Ui::set_clear_top`.
- An app started any other way draws the same row under the ordinary bar.
- The widget's things: buttons (a glyph, words, or both), choices, text fields (with a cross,
  or as wide as there is room for), a page's name, a path whose free room can be typed in,
  tabs, a place the app draws itself, and space. What an app shows is its own design's; what
  that leaves out goes behind the three dots.
- Calendar (63 and 67): the search field stays in the bar while it fits; else Search is in the
  menu and the field takes the views' place while it is used.
- Calculator (1): `window_bar::add_in` keeps the bar's things beside the History pane; its
  menus stay popups. The window is 21 lower than before.
- Text Editor (15): the 47 px row is gone. The arrows beside the tabs are gone too: the tabs
  that do not fit are in the menu, and the wheel still moves them. However its window is
  closed (the bar's Close, the window menu, mod+C, a tab's cross, Ctrl+W, its own menu), text
  that is not saved asks first.
- Settings (89 only): the page's name, and on a sub-page its title and Back, which left the
  page for the bar. The keyboard still goes to Back when a sub-page opens; from there Tab
  passes the search and the page list before the page's own controls. The window is as high
  as before with its bar (1014, at least 334).
- System monitor (12 to 14): the charts go back 1 minute, 5 minutes or 1 hour. Each history
  keeps 300 values of a second and 300 means of 12 seconds, four bytes each: 2400 bytes, never
  more, in memory only. There are 7 of them and one per processor thread, and 2 for the
  chosen process: 50 KB with 12 threads, 79 KB with 24. Add an app copies the installed app's
  own desktop file with sash-ui's `autostart`, as Settings does.
- The apps joined: one behaviour for all of them (docs/design.md, "Every app alike"); the
  toggle and its menu row come from `window_bar::sidebar_button` and `sidebar_entries`.
  Gallery and Settings got Ctrl+F. Settings' dialogs keep off its bar. Settings and the
  System monitor offer the same apps to start at login (`autostart::can_add`): shown in the
  launcher, read from a file, not in the list yet. Settings offered Sash's own apps too,
  whose entries are built in: adding one always failed.
- Pictures of every app with sash-wm's bar around it: `gpu_capture_app_bars`
  (sash-wm/src/tests/app_bars.rs), from the apps' own golden pictures.
- Known limits: in an app that hangs, its own things in the bar do nothing until it answers;
  the free part and the buttons do. The rectangles are applied at once, not with the
  surface's commit, so for a frame after a resize a press may meet the old ones.
- Render time, 10 windows with bars, release, headless GPU (p50/p95/p99, ms; the middle of the
  runs): 5120x1440 before 0.87/2.03/2.22, after 0.87/2.04/2.23, filled bars 0.87/1.99/2.21;
  3440x1440 before 0.77/1.99/2.14, after 0.77/1.99/2.15, filled 0.74/1.94/2.12.

## Files: archives (owner, 2026-12-25), as built

- Compress and Extract inside Files: `sash-files/src/archive.rs` (the work), `read.rs`,
  `zip_view.rs`, `tree.rs`, `stage.rs`, `write.rs`; `pack.rs` (the kinds, `Secret`);
  `app/ask.rs` (the dialogs), `app/choose.rs` and `choose.rs` (the file dialog, shared with
  Settings' Add pictures); `notices.rs`. Looks and words: docs/design.md, "ARCHIVES".
- Crates: zip 9.10.1, sevenz-rust2 0.30.0, tar 0.4.47, lzma-rust2 0.27.0, exact versions, no
  default features, no C, no bzip2. 15 crates new to Cargo.lock and second major versions of
  aes, block-buffer, cbc, cipher, crypto-common, digest, inout and sha2. Only Files' window
  links them: `io::Io::start` takes the archive code as a function pointer, and the shell's
  desktop gives none.
- deflate is flate2's Rust backend, the one every crate here has. zlib-rs is twice as fast at
  packing, but Cargo turns it on for the whole workspace: the shell and Settings would get it
  too, and every PNG written would change.
- Measured (a release build at low priority, 300 MB, zip with the final backend 100 MB; text
  and random data, MB/s, the most memory):
  - zip: packs 40 and 61, opens 479 and 5745, 4 MiB; with a password 40 and 58, 428 and 1344.
  - 7z and tar.xz pack with the same code: level 6 on one thread 2.7 and 3.9 MB/s with 96 MiB;
    level 6 on four threads 7.6 and 11.5 with 603 to 774 MiB; level 4 in blocks of 8 MiB on
    four threads 13.9 (text) with 267 MiB, for 91.2 MB instead of 85.4: the one used.
    Random data at level 4 with blocks of 16 MiB: 14.6 with 402 MiB.
  - Opening 7z 185 and 7400, with a password 181 and 2241; tar.xz 146 and 625; 3 to 13 MiB.
  - liblzma's own `xz -6` on the random data: 102 s on one thread, 32 s on four.
- Everything goes to a hidden folder beside the result first (`.sash-work-` and 16 random hex
  digits, 0700, held by a descriptor and an flock), written through descriptors of folders,
  each opened with O_NOFOLLOW; then one renameat2 with RENAME_NOREPLACE. Dropping the folder
  removes it: on success, cancel, error, a wrong password and a panic alike.
- After a crash or a power cut such a folder stays. When Files lists the folder it is in, a
  thread at low priority removes it if it has our name, mode 0700, the user's uid, is over a
  minute old and nobody holds its lock. Where the file system has no locks it is left.
- What is refused, whole: a name with "..", NUL, over 64 KiB or 128 folders deep; over
  500 000 entries; a zip list over 32 MiB, one whose entries share bytes or whose count is
  not what is in it; a declared size that does not fit; a decoder over 256 MiB (320 for the
  dictionaries of a 7z block together); more than 1 MiB of header for a tar entry.
- What is changed or left out: an absolute path loses its start; a part over 255 bytes is
  shortened, its ending kept; clashing names are numbered (also where only the disk finds them
  the same); set-id and sticky bits never come out, the owner always keeps reading and
  writing; devices, pipes and sockets are not made, nor links that leave the folder; symbolic
  links are made last, so nothing is written through one; a hard link is only made to a file
  that came out. A single thing whose name starts with a dot stays in a folder named after the
  archive, so nothing hidden lands in a home by itself. What was left out is counted and said.
- Real sizes are held by the room on the disk, looked at every 64 MiB or 1024 files: 1 GiB
  stays free, or a twentieth of a small disk, or a quarter of what is free. There is no cap
  on the ratio: Cancel works at every block.
- Passwords: in the field, then in `Secret` (overwritten when the last holder goes; the job
  that comes back has none), never in Debug, a log, a file, a notification or a command line.
  The crates make copies of their own that Files cannot overwrite (known limit). While one is typed the compositor keeps the keys from the screen reader.
- A locked zip is written with AES-256 and its names show; a locked 7z hides the names
  too. The old ZipCrypto is never written. It is read, with the password: a wrong one is
  caught by the one check byte or by the checksum at the end, and until then nothing leaves
  the hidden folder.
- The work runs on a thread of its own (nice 10, which gives it the disk's lowest best-effort
  place). A panic in a crate ends that thread and is an error; its message is never printed.
- Not opened: .tar.bz2 and .tar.zst, .rar; zip entries packed with bzip2, LZMA, PPMd or
  zstd; 7z blocks with Deflate, bzip2 or PPMd; archives in parts. They say "Files cannot open
  this archive" or stay with another app.
- .tar.gz, .tgz and .gz (owner, 2026-12-26): only opened. flate2 is a direct dependency, the
  version and Rust backend already in the tree. The gzip says nothing of what is in it: a tar
  file is known by its first header, or by the name .tar.gz or .tgz; anything else is one
  file, named as the archive less ".gz" (the name inside the gzip is not looked at, its date
  is used). Several gzips in one file are read as one, each with its checksum. Zeros behind it
  are padding. Other bytes there are ignored after a tar file's end, as tar does; before that
  end, and behind a single file, they are damage. Its own fields are at most 64 KiB each.
- Nothing waits for a named pipe (2026-12-26; `sash_ui::plain`, the one
  opener of sash-ui, Files, the shell and Settings): what lies in a user's folder is opened with
  O_NONBLOCK and then looked at through the descriptor, also when it was swapped after
  the listing: copying, thumbnails and picture sizes, the Trash's info, archives and the
  small files each keeps, startup entries, desktop files, icons, wallpapers, the default apps
  and recent-files lists, VPN files, covers. Links work where they did. Listing, sizes and
  rights open no file. Each has a test with a deadline. sash-wm has its own small opener
  (sash-wm/src/plain.rs), as it does not depend on sash-ui:
  - An X lock (`/tmp/.X<n>-lock`, where any user may put anything): only a plain file of at
    most 11 bytes, what a lock holds, is read; never a link. Anything else means the number is
    taken and stays as it is; only a plain lock of a process that is gone is removed.
  - The X socket folder must be root's or the user's own, a real folder, and sticky if others
    may write to it; otherwise there are no X11 apps. A number whose three socket names cannot
    be freed is passed over.
  - Without the shim Smithay looks for a number itself and opens each lock it finds, so sash-wm
    gives it one that is free. Known limit: in the instant between sash-wm freeing its lock and
    Smithay making its own, another user could still put a pipe there; only a change in
    Smithay closes that.
  - The settings file: a link to one still works. One that cannot be read (too large, not text,
    not a regular file) gives the defaults, logged in fixed words, and stays as it is until a
    setting changes, which replaces it, as before. The temporary file is always a new one.
- Notifications: with a result, "Show in Files" asks org.freedesktop.FileManager1 to show it,
  with the click's activation token. After its window is closed Files waits for that button or
  for the notification to go, at most 10 minutes (PROPOSAL), with no window and no connection
  to the compositor.

## The window buttons' icon theme (owner, 2026-12-25), as built

libadwaita and Firefox ignore the GTK theme and take their window buttons from the icon theme
(`window-close-symbolic` and the like). Sash's icon theme gives them Sash's shapes.

- `data/icons/Sash`, installed as `/usr/share/icons/Sash` by tools/install-sash.sh: an
  index.theme (from sash-theme) with `Inherits=Adwaita,hicolor` and four symbolic SVGs (from
  sash-wm's `glyphs.rs`, as the GTK themes' are). One filled path each: no colour, clip or
  transform. `SASH_WRITE_GTK_THEME=1 cargo test -p sash-wm -p sash-theme` rewrites them;
  tests fail when a file is out of date, refused by Sash's SVG limits, or not the shape
  sash-wm draws. No icon cache: GTK lists a folder without one, and an old cache hides icons.
- `Inherits` is fixed in a root-owned file, so one theme cannot stand over whatever is chosen.
  The portal therefore answers `org.gnome.desktop.interface` `icon-theme` like this:

| Settings > Icon theme | GNOME's own setting (the gtk backend) | Answer |
|---|---|---|
| a theme, installed | any | that theme (its own window buttons) |
| System, or a theme no longer installed | Adwaita (GNOME's default) | Sash |
| the same | another theme | none: the gtk backend's answer stands |
| the same | no answer | none, as before |

- So a chosen theme never loses an icon, and never gets Sash's buttons. The other way, a theme
  made for each installed one, would need root at every change or files in the user's folders.
- New for GTK apps: the icon theme chosen in Settings now reaches them, live; before, it was
  only Sash's own apps'. Nothing is written to dconf, settings.ini or the user's folders.
- The gtk backend is asked at each read, over the bus, never started for it. Only installed
  themes are named: GTK 4 told of a missing theme shows no theme icon at all (GTK 3 falls back
  to Adwaita).
- Sash's own apps: no change. The theme is not in Settings' list (`Themes::installed`), and
  the default lookup never reads it.
- Who reads the key:
  - GTK 3 (GTK_USE_PORTAL=1) and GTK 4 (GDK_DEBUG=portals), so the apps Sash starts;
  - Firefox through GTK 3: its style sheet names these four icons (read in the installed
    package, not run);
  - Qt 6 asks the portal for gtk-theme and color-scheme, not for icons (from its strings);
    only its GTK 3 platform plugin follows GTK's icon theme;
  - Flatpak apps through the portal; Flatpak shows them the host's icon folder
    (`/run/host/share/icons`), so they should find the theme (not run).
- Probe (tools/gtk-theme/icon-cases.sh: the headless harness, a private bus, a throwaway
  home; GTK 3.24.52, GTK 4.24.2, libadwaita 1.10.0): with `Sash` answered, the four buttons are
  Sash's and every other of the 1109 to 1128 names, at 16, 24, 32, 48 and 128 px, is the same
  file as under Adwaita, in all three; a change to another theme and back is followed live by
  a running libadwaita window. Its header bar was drawn and looked at.
- Known limits: libadwaita draws its round plate behind each button (its own style); the close
  shape also shows where such apps use that icon (closing a tab, a toast); when the choice goes
  back to System with no gtk backend, running apps keep the old theme until restarted; a change
  of GNOME's own setting is passed on by the portal to running apps as it is, whatever Settings
  says, until they are restarted; apps not started by Sash read GSettings.

## DM Sans everywhere (owner, 2026-12-26), as built

- One typeface for every interface text: sash-text's default face is DM Sans, so the apps, the
  shell, the dialogs, the lock and login screens and sash-wm's titles follow. The second way of
  asking for it by name is gone (`Family` is DM Sans or JetBrains Mono). Its optical size is the
  text's size in logical px (9 to 40), one rule in one place (`FontData::variations`). Code and
  the Text Editor's text stay JetBrains Mono. Sizes and weights are unchanged.
- Manrope, its licence and its NOTICE entry are gone from the repository. The setting for the
  interface font still chooses only the size. The portal's font-name answer and the GTK themes
  name DM Sans.
- tools/install-sash.sh installs DM Sans with its licence in /usr/share/fonts/sash. It removes
  the Manrope file it installed before only when that is a plain file with exactly the checksum
  Sash shipped, and only once the installed shell no longer uses it; anything else stays. An app
  already running keeps the font it has open until it restarts; a program that still asks for
  Manrope by name then gets fontconfig's nearest font.
- Characters:

| | Manrope | DM Sans |
|---|---|---|
| characters | 678 | 403 |
| Danish, the usual accents | yes | yes |
| Greek, Cyrillic, Vietnamese, some signs (№ ₿ ₩, raised and lowered figures) | yes | no (315) |

  The fallback fonts catch them, Noto Sans first, in the regular weight only; of the 315 only
  ↵, ∅ and 6 private-use characters are not in Noto Sans Regular. On Debian that is the package
  fonts-noto-core. The fallback fonts are now also found where Arch puts them (`ELSEWHERE`);
  before, a computer with Arch had only the colour emoji, so Greek or Chinese text would now
  have been boxes.
- Figures: DM Sans has no tabular ones. `Node::steady` gives a label the width of its text with
  every digit a "0" (docs/design.md, "Type", has the places), so what stands beside it stays
  still. The price: a little more room after a figure with "1"s in it.
- Lines are lower (1.302 of the size, Manrope 1.366; 17 px instead of 18 at 13): rows made of
  text are 1 px shorter a line, pages 2 to 5 px, dialogs about 4. Password dots stand closer. A
  few long texts wrap a word earlier or lose a letter or two before the "…"; nothing is cut that
  was whole except such names in Disk Map's boxes and a few search hints.
- Sizes (release, this computer, 8b1752e before): every program that draws text is about 160 KB
  smaller (sash-wm 20 449 688 to 20 284 440 bytes, sash-shell 30 382 968 to 30 223 760,
  sash-greeter 15 330 520 to 15 169 264); sash-dm is the same.
- Time: a new title in a bar 16 µs before, 18.5 µs after (medians of 200, four runs each); a
  width change 9.6 and 9.3 µs; an unchanged title 40 ns both. A 40-character line, cold: 54 to
  61 µs before, 59 to 64 after at scale 1. 1000 titles: the glyph cache 5, 7 and 11 KiB before,
  4, 7 and 10 after (scales 1, 1.5 and 2), the heap 1 to 3 KiB less.

## Bugs found while the README pictures were made (2026-12-26), as fixed

- Disk Map's note, "Show all files" and Count again lay in the sidebar under "About": they
  were placed beside the last control there was, which was the page's Back button until that
  moved into the window's bar. The page header now gives its row to the page
  (`controls::add_sub_header`). Every debug build checks that each control of a page lies in
  its card (`rebuild_now`), so every test of Settings does.
- The switchers and the dock's menu cut the bar off the pictures of Sash's own apps. They show
  the whole window now: sash-wm draws the tone behind and the buttons over the app's surface
  (`decorations::preview_elements`), as on the window itself; the Terminal's too, with its own
  tone, its slim row in a tile and the administrator's red.
- Calculator: Enter pressed the control a mouse click had left the focus on. Only a control
  reached with the keyboard (the focus ring shows) is pressed now.
- Toasts: each is a surface of its own with its shadow in it, so one's shadow lay on the next.
  The shell tells each toast where the others are drawn and it leaves the shadow out there.
- Light theme, glass on: the glass's fills (white 34%) were used on the opaque white page of
  the glass windows too, so Calendar's "Today" and arrows, Gallery's and Software's plain
  buttons had no visible shape. What stands on an opaque surface in such a window has the
  plain fills and lines now (`Ui::theme_at`); its text keeps the glass's tokens, so dark is
  unchanged. Most apps' kept pictures have the glass off, so they never showed it. Files has
  its own tokens and is unchanged.
- Lock screen and login screen: Escape emptied the password field, but its dots and caret stayed
  on the screen until something else was drawn. What a key's answer changes is drawn again with
  what the key itself changed now (`LockScreen::take`); the tick of the keyring dialog's choice
  had the same fault (`Dialog::take`). The polkit prompt is drawn whole after every input.
  Tests compare the pixels with a full drawing.

## Files' three dots and the bar's plus (owner, 2026-12-26), as built

- The three dots in Files' bar did nothing since Files' new window (82ab81b): the menu opens at
  its button, and the field that kept the button was never set again once the shared window bar
  made it. The button is now looked up by what it does, and the field is gone. The menu ends
  where the dots end, 4 under the bar ("WINDOW BAR"); it was centred under them in the code.
- Found beside it: when a page was built again between a press and its release (an answer from
  the disk, the System monitor's every second), the click was lost, in every app. `Ui` now
  remembers the pressed widget's name and place; the same one still there at the release is
  clicked, and nothing else that came there is.
- "New tab" in the bar, first of the right's things (docs/design.md, "FILES"). Behind the three
  dots it takes the place of the menu's own row, so New tab is there once.
- Tests: `the_three_dots_open_their_menu` (real presses through sash-wm: tiled, floating, small,
  maximized, snapped, icons and list, an empty folder, two tabs, a page built again under the
  press), `a_page_built_again_under_a_press_keeps_the_click`, `the_bar_has_a_plus`; and by hand
  `gpu_the_three_dots_of_every_app`, the seven real programs that have such a menu.

## Terminal, step 1 (owner, 2026-12-26; design 91), as built

- docs/terminal-investigation.md, the owner's answers all as recommended: `alacritty_terminal`
  0.26.0 (default features off, pinned) and what it brings (vte, parking_lot, parking_lot_core,
  lock_api, signal-hook, rustix-openpty, home, a second base64; miow is in Cargo.lock for
  Windows and never built); the crate and program `sash-terminal`, shown as "Terminal"; Super+Enter;
  foot behind it; the slim row in a tile for a password and an administrator (always there since
  step 2). Not asked, so not built: one process for windows made of tabs, any setting. Tabs, splits, marks, links, search,
  the finished notice, settings and the drop-down are steps 2 to 5.
- Parts (sash-terminal/src): `shell` (the pseudoterminal and its thread), `guard` and `engine`
  (alacritty_terminal behind our own interface; its own processes and event loop are not used),
  `atlas` and `grid` (the letters and the picture), `keys`, `mouse`, `paste`, `front` (what the
  kernel says runs), `app` (the window).
- Starting: Files' small role; `start_terminal` and `App::Terminal` for `start_new` (sash_shell_v1
  version 30); the dock and the launcher as the other apps. mod+Return opens a Terminal each time;
  another terminal (foot, as before) when it is not installed or not root's, when 16 run, when it
  ends with an error or without a window, and beside it when no window shows within 5 s
  (PROPOSAL). sash-wm does this alone, so it is also the way out while the shell is dead.
- sash_window_bar_v1 version 2: `set_tone` (the sheet's colour, the administrator's red, behind
  the bar), `set_content` (in a tile: the first 34 rows are text) and `new_window` (another
  window of the asking app itself; only while its window has the keyboard).
- The shell: the user's from the password database when /etc/shells lists it, else bash, else sh;
  interactive, not a login shell; a session and a terminal of its own; the environment apps get
  plus TERM, COLORTERM, TERM_PROGRAM and SHELL; every descriptor but 0, 1 and 2 close-on-exec;
  signals as by default. Its end is seen by a pidfd; closing the window hangs up.
- What is printed is untrusted. The engine's known faults are held off in `guard`: too many
  keyboard modes (a panic), titles put aside, accents on one letter and commands without an end
  (memory), the view and what is selected left beyond the history (a panic when it is copied),
  a character cut between two reads (vte 0.15.0 loses letters after it). If it panics all the same, the screen starts over
  empty and the window lives. A program's title is not shown anywhere. Reading the clipboard is
  never answered; writing it (OSC 52) only while the window is in use, and it is said. Links and
  the bell are ignored until their steps. Nothing printed, typed or pasted is logged; a panic
  names a place only; core dumps are off (the shell gets its own limit back).
- Caps: 256 KiB printed and not read (the program waits), 16 MiB typed and not taken, 64 KiB of
  answers, 4 MiB pasted, 10 000 lines, 64 KiB a command, 9 accents, 4096 letters or 8 MiB in the
  store.
- Drawing: each letter once per size and weight as a mask, cells of whole device pixels, only
  lines that look different, on up to 4 threads from 700 000 pixels on. At most 2 ms of reading
  before the window looks at its other events, so Ctrl+C stays quick; after a picture of 4
  million pixels or more, 8.3 ms until the next (about 120 a second).
- Keys go to the program raw (`App::raw_keys` in sash-ui): the usual codes, and kitty's when a
  program asks. The window's own: docs/design.md and the menu; Ctrl and plus, minus, 0 for the
  text's size; Shift with Page Up and Page Down.
- Passwords: the kernel's word for "echo off, line by line"; then the bar says it, the emoji
  picker does not open and the screen reader gets no keys.
- Measured (release, this computer, the real program in a tile under sash-wm's test harness with
  a fixed shell; microseconds p50/p95/p99; `the_real_window_measured`). "All" is all of the
  window's own work for a picture: reading, looking and drawing. Copying the buffer and showing
  it are not in it.

  | Window (pixels) | Cells | Typing, all | Everything new, all | Its drawing | Printed without a pause, all | Memory at first / full history |
  |---|---|---|---|---|---|---|
  | 826x570 | 100x32 | 23/70/82 | 652/893/968 | 543/763/810 | 546/897/1259 | 17 / 43 MB |
  | 2558x1438 | 316x83 | 25/77/105 | 2524/3074/3381 | 1887/2403/2618 | 2562/3433/4455 | 39 / 115 MB |
  | 2556x1436, scale 2 | 156x40 | 68/114/150 | 1424/2013/2333 | 1233/1810/2017 | 2042/3178/3472 | 43 / 77 MB |
  | 5118x1438 | 636x83 | 28/78/93 | 5558/6289/6519 | 4333/5032/5279 | 5852/8884/9436 | 70 / 221 MB |

  A 240 Hz picture has 4.17 ms: all but the widest window is within it when everything changes
  (the p99 of 2558x1438 with printing is 4.5). Idle: 0 pictures in 3 s, in every run.
- Two faults the measuring found, both mended: the sheet was blended over the empty window by the
  general path (6.9 of 8.5 ms at 2558x1438), now it is set; and wakes that came while one was
  handled were handled first, so a flood held keys and pictures back for 73 to 144 ms (now 0.5
  to 6).
- The long random run (`any_output_long_run`, release): 374 000 random sessions of up to 120 steps in 300 s, nothing found.
- Tried in the window by hand-made tests with a scratch home: nvim (typing, the wheel, another
  size, leaving), fish and bash (keys, Ctrl+C, history's place), all 256 colours, true colours
  and box drawings. Not tried, as they are not installed here: vim, less, htop, tmux.
- Known limits: programs that write very many differently coloured underlines or accents into the
  whole history can take about 1 GB (10 000 lines of 636 columns); emoji made of several are drawn
  one by one; no input methods; right-to-left text is not turned; no selecting by keyboard and
  no screen reader for the text until step 6; Clear keeps only the last line of a prompt of
  several; the pointer stays an arrow over the text; the text's size is forgotten with the window;
  an administrator is seen when the program in front runs as root, not a root shell on another
  computer (step 2).

## Terminal, step 2 (owner, 2026-12-26; design 91), as built

- Step 2 of docs/terminal-investigation.md: tabs, search, links and paths, dropped files, "another
  computer" and the menu's new rows. Not built, as planned: splits, marks and the command strip,
  settings, the drop-down, dragging a tab out of the window.
- Its icon is the owner's own terminal.svg (sash-ui/icons/apps), unchanged.
- Parts (sash-terminal/src): `app/tab` (one shell and all that is its own), `app/search` and `find`,
  `app/links`, `link` (what a place in the text names) and `opener` (what that opens in).
- Tabs: each has its own shell, screen, history and search; one store of letters and one picture
  for all. What does not show is read all the same, 1 ms a turn for all of those together (2 ms
  for the one that shows), and never drawn. Only the one that shows may put something on the
  clipboard, and only while the window is in use. A new tab starts in the folder the shown shell is
  in (from the kernel), else the home folder; at most 34.
- The keys: Ctrl+Shift+T and W, Ctrl+Tab and Ctrl+Shift+Tab, Alt+1 to 9. With one tab the last
  three are the program's. In a nested sash-wm Alt+1 to 9 are the workspaces' (its modifier).
- Closing asks only while a program runs, and names it: the kernel's name of the program in front
  ("cargo", never its arguments, which can hold secrets).
- Another computer: the program in front is `ssh`; the name is the one typed, from its arguments
  (nothing is asked of the network). No file there is ours: only web links open. A lock for a
  password and the shield come first. Other ways to another computer (mosh, a container) and what
  runs there are not seen.
- Search is Sash's own, letter by letter over wrapped lines: the engine's never ends on some text
  (half of a wide letter; alacritty's issue 9134). At most 256 letters looked for and the last
  9999 places kept; while something prints it looks again at most every 144 ms. Never logged, gone
  with the tab.
- Links (OSC 8), web addresses and paths are looked for only at the place pointed at, only with
  Ctrl held, and open only on a click (or Ctrl+Enter in the search). http and https go to the
  default browser; a path only when it is there, by its type: text in the Text Editor at the line,
  folders in Files, the rest in their app. Never: programs, installers, .desktop files, pipes and
  devices, `file://` links of another computer, any other kind of link. What it opens in shows
  first; for a link the real address. Whether a path is there is looked up on a thread of its own.
  A link's address is kept once (2048 bytes each, 4 MiB together), not in every cell.
- sash_text_editor_v1 version 2: `open_at` (a path, a line, a column), checked as `open` is and
  passed on; an editor that knows only version 1 gets `open`. The Terminal may send it and
  sash_files_v1's `open`, nothing else of either.
- Dropped files are typed as a paste, in quotes that sh, bash, zsh and fish read alike; a name with
  a line's end or a hidden character is refused.
- Measured (release, this computer). `the_real_window_measured`, in microseconds p50/p95/p99, all of
  the window's own work for a picture, as after step 1 or a little less: 2558x1438 typing 26/66/71,
  everything new 2539/2844/2898, printed without a pause 2051/2850/3974; 5118x1438 33/70/84,
  5188/5542/5779, 6110/7666/7757; memory 18 / 43 MB at 826x570, 40 / 116 MB at 2558x1438; idle 0
  pictures in 3 s. Tabs behind that print without a pause (`tabs_behind_measured`) keep the window
  from its keys for 1.1/1.5/1.6 ms with 33 of them (7.6 at the 99th before they were read in turns).
  Looking through a full history (`a_full_history_measured`): 2.4 ms at 100 columns, 9.3 at 316,
  16.5 at 636, each time the searched letters change or, while something prints, every 144 ms.
- The row in a tile (owner, 2026-12-26: "do so theres always a plus like in files"), superseding
  the slim row that came only for several tabs, another computer, a password or an administrator:
  it is always there, so the text starts at the same place in every window and nothing that comes
  or goes in the row moves it. A tile that floats at its place keeps its lines, and the shell is
  told a size only when the window's changes, once. The Terminal no longer sends
  sash_window_bar_v1's `set_content` (nothing does now; the request stays in the protocol), and the
  menu on the text no longer repeats the bar's. Tests: `a_tile_with_one_tab_leads_to_a_second`
  (real presses through sash-wm), `a_tile_keeps_its_row_and_the_text_stays_put`,
  `the_shell_is_told_its_size_once`, `the_plus_is_there_in_any_tile`. sash-wm's tests use
  sash-terminal (a dev-dependency only, as sash-files).
- Known limits: the ring of a running program stands still; no tab can be moved or dragged out; a
  path with spaces is found only as a program's own link; a search does not find what is split
  by a program's own line ends; nothing says that a tab behind has something new (step 3).
- Copying (2026-12-27): what is selected is put together by Sash's own `Engine::copied`. The engine's
  0.26.0 took the letter of the line above for a wide letter that did not fit at the end of the last
  line (at the first line there is, it panicked: nothing was copied), and lost a line that starts
  with half a wide letter. Found by the random test; its seed is in sash-terminal/proptest-regressions.

## Shared components, step 1: sections, rows and radio buttons (owner, 2026-12-26), as built

- The boards are in docs/components, the comparison, the owner's answer and the nine steps in
  docs/components-investigation.md, the values in docs/design.md ("ROWS AND SECTIONS").
- sash-ui: `rows` (the page's width, headings, rows and what stands in them),
  `controls::add_radio_group`, `add_radio` and `add_radio_face`, a bare `Dropdown` for a row's end,
  and in the tree `Node::whole` (a click on it works its one control: `Tree::works`) and
  `Node::bleed` (drawn and hit past its place, the layout unchanged). Whether a row has one
  clear control is worked out from what is in it when it is clicked, so an app says nothing.
- Moved and the old ones deleted: every page of Settings; System monitor's startup apps;
  Software's updates, what an app can reach, the clean-up; Gallery's details and the headings of
  its Edit pane; Files' Properties; the headings of Calculator's history; the log out question.
- Kept, being other parts with a step of their own: headings in sidebars (5) and menus (3), rows of
  lists and tables (5, 6), the rows in the shell's prompts (4), titles over a shelf or a list
  (Software, Calendar: 21/600, not a section heading), the launcher's (its own design, 78).
- A slider's knob was white on white once the grey boxes were gone; it has the board's line and
  shadow now, in every window (`raised_knob`).
- Four sentences in Settings are shorter, since rows are 620 wide. Gallery's strings and all
  others are unchanged.
- The window of all parts: `cargo run -p sash-ui --example components [1 | 1.5 | 2]`, debug builds
  only. Every part in every state, dark beside light; the part under "normal" works by pointer and
  keyboard. Ctrl+1, 2 and 3 choose the scale. A new part is a line in `PARTS`
  (sash-ui/examples/components/parts.rs). tools/check-release.sh proves it is in no program and
  not in the installer; sash-ui/tests/components.rs compares its picture and lists the looks that
  are still missing (`every_state_shows`), which fails when one of them is made and not taken off.
- The window shows what later steps must mend: the disabled accent button cannot be read in light,
  switches and sliders do not answer the pointer, disabled fields look like the others (steps 2, 8).
- Tests: a click anywhere on each kind of row, and beside the controls where it must do nothing; the
  boards' measures; one keyboard stop a row; Settings at 480 x 334 and at 5120 x 1440 (at most 620
  wide, Tab from the top down, nothing drawn at rest); the parts window as a real process, sealed,
  drawing nothing at rest.

## Shared components, step 2: buttons and choices in every state (owner, 2026-12-27), as built

- The values are in docs/design.md ("BUTTONS AND CHOICES"); the boards decided every clash (the
  answers in docs/components-investigation.md, section 3).
- sash-ui `controls`: `Push` with a `Tone` (plain, accent, danger, bare) for every button, with a
  glyph, a menu, chosen, working or disabled; `add_split_button`, `add_checkbox` and
  `add_tick_box` with `Tick::Some`, `add_coloured_dropdown`; in the tree `Node::icon_button`,
  `Node::when_off`, `Reacts` (what pointing at a thing does to it) and a slider with a middle, a
  video's seek bar and level bars. `Node::button` and the apps' own versions are gone.
- Movement is sash-ui's: hover, press and the switch's knob take 144 ms and follow
  effects.animations. The knob starts from where it is drawn; a page built again in the middle goes
  on with it. The shell's prompts now ask for frames until theirs has come to rest.
- Every switch slides (owner, 2026-12-27: the glass effect's jumped, Wi-Fi's slid). A setting's
  page is built again twice before it is drawn, for the press and for sash-wm's answer, and the
  second build lost the knob; Wi-Fi's is built once. Now a switch built again counts as seen when
  the one it replaces was. A knob sets out with the first frame that shows it: the clock in sash-ui
  stands still at rest, so a change from elsewhere, or an answer that took longer than 144 ms, was
  over before it was seen. A page built in a new `Ui` (Files' Properties) goes on with
  `Ui::go_on_from`. The Animations switch itself jumps, by its own rule. Tests:
  sash-ui/tests/support/sliding.rs, used in choices.rs and in the tests of Settings (every switch
  of every page), Files, Software, System monitor and the shell.
- Nothing shrinks while pressed. The glyphs' line is 1.7 (drawn so; the files are unchanged); the
  window's three buttons, the lock and the login screen keep 2.
- Where a shared part did not fit: Settings' city chooser has three regions and two cities a line
  under 560 (PROPOSAL); the Text Editor's find bar needs 331 beside its field (300 before);
  Gallery's five crop ratios are a dropdown, "Crop to".
- Kept by their own look, with the reasons: docs/design.md, at the end of the section.
- For a screen reader: a checkbox can be mixed, a button says that it opens a menu, that it is
  chosen, or that it is busy.
- The lock and the login screen look as before at rest. Their words' buttons no longer shrink when
  pressed.
- Tests: sash-ui/tests/choices.rs (the knob slides, turns back, draws only its switch again and
  rests at 0 frames; Animations off; a working button; a split button's halves), contrast of every
  pair, the parts window's picture at 1, 1.5 and 2, a small-size picture of the find bar,
  Calendar's repeat card and the city chooser.
- Contrast under 4.5 while pointed at or pressed (at rest everything passes; no token changed): the
  danger button's words 4.33 and 3.96 on the dark page, 4.02 and 3.68 on the dark raised surface,
  4.50 and 4.27 on the light page, 4.14 and 3.93 on the light raised one; a segment that is not
  chosen on the light raised surface 4.37 and 4.16.
- Measured (release, this computer; step 2 against 9a142e6, three runs of each in turn, medians),
  scrolling as in "Smooth scrolling". Files is the same: the window's work for a picture p50/p95 in
  ms at 5120x1440, the grid 3.27/4.22 (3.11/4.12 before), the list 2.11/3.24 (2.17/3.14 before).
  Settings takes 0.1 to 0.2 ms longer, on pages with many controls: 1100x700 Keyboard 0.96/1.08
  (0.87/0.95), Appearance 1.38/1.52 (1.36/1.51), Desktop 1.11/1.50 (0.90/1.31); through sash-wm at
  900x600 a roll 1.06/1.23 (0.92/1.08), at 1400x900 1.36/1.48 (1.19/1.39). At 2560x1440 and above
  nothing in Settings scrolls. This compares with step 1 as built; step 1 itself was not measured
  against what was before it.

## Files: groups that follow the sorting (owner, 2026-12-27), as built

- The board is docs/components/94-files-groups.html (88 beside it has the menu); the values are in
  docs/design.md ("GROUP HEADING", and "Groups" under "FILES").
- sash-ui `group_heading::GroupHeading` is the shared part, in the parts window with every state. It
  rests on a new kind of placed child, `Node::sticks(y, until)`: at its place in a scroll container,
  held at the top while its part is scrolled past, pushed out by the part's end. The tree is not
  built or laid out again for it; the drawing follows `sash_ui::scroll`'s glide by whole physical
  pixels, and a press meets what is seen. `Node::on_point` and `Node::points` show a thing while
  something around it is pointed at or has the keyboard, by drawing only.
- sash-files `groups.rs` works out the order and the groups from the sorted items alone (no names,
  no window); `app/grouping.rs` has folding, "Select all", the keyboard and what stays in place.
- `files-views` lines have an optional fourth field, `flat`, for a folder with groups turned off,
  and `kind` as a sorting. Lines written before mean groups on. A line that cannot be read is
  skipped alone. A folder is in that file only if its view or sorting was changed in it, so that is
  what "already set" means; nothing in it is rewritten by itself.
- In the Trash the date is the one in the .trashinfo; an item with none uses its own.
- Known limits: a build from before this that meets `kind` in `files-views` starts that file
  afresh; folding is not animated; only a new file slides, not one that goes away.
- The list's columns are the board's (144 and 72). The date goes under a name of 199 now (PROPOSAL):
  the 144 from before would have kept it in the smallest window, where the board leaves it out.
- The icons begin 1 px under the page's upper line, so a heading that stays never covers it.
- Tests: sash-ui/tests/group_heading.rs (held, pushed, in a glide at 1, 1.5 and 2, what it covers, 0
  frames at rest, Tab, the screen reader), sash-files/tests/groups.rs (each sorting, off, one group,
  folding, "Select all", the keyboard, search, Trash, midnight, a new file, nothing built again on
  scrolling), the parts window at three scales. `SASH_GROUPS_PICTURES=<folder> cargo test -p
  sash-files --test groups -- --ignored pictures` draws every state with made-up files.
- Measured (release, this computer, 10,000 files; before the groups, then with them; p50/p95 in ms):
  opening newest first 0.87/0.98, 1.52/1.69; sorting by name 3.25/3.52, 3.35/3.57, by date 0.54/0.74,
  1.06/1.21, by size 0.64/0.65, 0.74/0.75; the folder in memory 7.7 and 8.5 MiB. The work for a
  picture while it glides: the list at 1100x700 0.48/0.65, 0.50/0.67, at 2560x1440 1.25/1.62,
  1.29/1.70, at 5120x1440 3.18/4.31, 3.45/4.98; the icons 0.37/0.42, 0.38/0.44, then 1.27/1.41,
  1.33/1.79, then 4.27/5.16, 4.24/5.17. One run of each.

## Two docks after another side was chosen (owner, 2026-12-27), fixed

- Seen: beside the dock, now at the bottom, a second one stood at the right, only glass and an
  outline. sash-wm's settings reach the shell before `Shell::start`. With a saved side other than
  the bottom, `sync_dock_sides` made the dock's surface there and `start` made another over it: the
  first was forgotten, so never drawn, never destroyed, and it reserved its own 94 px beside the
  real one's from the login on. Moving the dock took only the real one away. It had been so since
  the dock could be at a side.
- Now the docks' surfaces are made by `start` and after it only, and `make_dock_surface` lets go of
  a surface the dock still had. The shell's other panels are made after the start and close the one
  they replace first.
- sash-wm drew the forgotten surface rightly: it had a (clear) picture. But a popup that has none
  yet could get its glass a frame early: glass and its edge are now drawn under a picture only
  (blur.rs, `has_picture`).
- Tests: sash-wm/src/tests/dock_moves.rs (each saved side, with one and two monitors, auto-hide on
  and off; every side to every other from the dock's menu and from Settings, with the menu, the
  launcher or the clock panel open; with a GPU, frames drawn as a display draws them, only what
  changed over older buffers, against the whole picture).

## start-sash (owner, 2026-12-27), as built

- `data/start-sash`, a `/bin/sh` script installed as `/usr/bin/start-sash` (root, 0755) by every run
  of tools/install-sash.sh. The name is the owner's. No options, no settings; what it does where:
  docs/development.md ("start-sash").
- After a plain console login compared with a login through sash-dm (read from the code and the
  installed unit files on Arch, not from a running session):

  | Part | On the console | Who does it |
  | --- | --- | --- |
  | logind session, XDG_RUNTIME_DIR, the user manager, the session bus | there | pam_systemd in the console's login; dbus.socket. With no bus (OpenRC and others) start-sash starts sash-wm inside `dbus-run-session`; without that program it says so and goes on |
  | Login profile | bash, zsh, ksh and sh have read it. fish and others have not read /etc/profile and ~/.profile: **start-sash does**, in sash-dm's order | start-sash |
  | environment.d | goes to the user manager's services only | systemd, the same for every login |
  | XDG_CURRENT_DESKTOP, XDG_SESSION_TYPE for apps, D-Bus and the user manager | Sash, wayland | sash-wm and session_env.rs, every login |
  | Portals, AT-SPI | on first use | D-Bus activation; Sash's portal backend is the shell |
  | Autostart, Xwayland, sashapps.slice, the session log | as after any login | the shell and sash-wm |
  | PipeWire, WirePlumber | enabled (Arch does it for everyone), else started at the login | systemd, the shell |
  | The Secret Service | oo7 when its unit is enabled; one with an activation file on first use; else started at the login | systemd, D-Bus, the shell |
  | The keyring open | no, unless /etc/pam.d/login has the lines | Sash asks once at the login ("The login keyring", below) |
  | logind's Type | `tty`; `wayland` while Sash runs | start-sash sets XDG_SESSION_TYPE and libseat tells logind; oo7 asks in a window only then |

- Leaving Sash comes back to the console, still logged in, so the user manager goes on, unlike
  after a login manager's logout. The desktop's services are stopped (below); the sound and an
  open keyring stay until the console's logout.
- A profile that itself ends in start-sash starts Sash once (SASH_STARTING, dropped by sash-wm's
  clean environment).
- Sash on another console is found in /proc: a program of this user named sash-wm whose starting
  environment had no display. A sash-wm forced to `--backend drm` from inside a desktop is missed.
  Only a start on a console is stopped by it, not Sash in a window of another desktop.
- Tests: sash-wm/tests/start_sash.rs (stand-ins and a made-up /proc). Not tried on a real console.

### Session services for every login (owner, 2026-12-27), as built

The same after ly, GDM, sash-dm and start-sash; never nested, never for the login screen, never in
tests. Nothing is enabled.

- **At the login**, once the compositor has answered the shell (sash-shell/src/session_services.rs,
  on threads of its own, after session_env.rs has told the bus and systemd the display):
  1. `sash-session.target` (data/systemd/user), which brings `graphical-session.target`. Portals and
     other desktop services belong to that; oo7-portal does not run without it. No
     xdg-desktop-autostart.target: the shell starts those apps itself.
  2. The sound: `pipewire.socket`, `wireplumber.service`, `pipewire-pulse.socket`, each only if
     nothing is there. Not `Wants=` of the target, as first proposed: starting them ends a running
     PulseAudio (`Conflicts=`) and takes the socket from a PipeWire started by hand. Both are left
     alone.
  3. The Secret Service: only if `org.freedesktop.secrets` has no owner and D-Bus does not start it
     on first use, the unit systemd knows as `dbus-org.freedesktop.secrets.service`.
  4. The login keyring, opened when there is one and it is closed ("The login keyring", below).
  5. The startup apps, once this is done: they may want the keyring. They wait 1 s for the
     session's bus, then 3 s for the services, and only while a question about the keyring may be
     open longer (all PROPOSAL).
- What is missing or fails is one log line in fixed words. No notification, also with no Secret
  Service at all (owner).
- A PipeWire that comes after the shell is found: the volume is read again with the status button's
  timer, and screen sharing looks for PipeWire again when an app asks and it was not there or had
  gone (`SessionPipeWire`; the shell waits 1 s for it at most, PROPOSAL).
- **At the end** sash-wm runs `/usr/bin/systemctl --user --no-block stop sash-session.target`
  (session_end.rs). Started when the event loop ends and waited for last, 2 s at most, while the
  display is given back.
  - A signal (shutdown, the login manager ending the session) or an error: started, not waited for.
    A crash: nothing, and the target stays until the next session ends or the user manager does.
  - Logging in again quickly: `--no-block` hands the stop in before sash-wm is gone, so the next
    login's start comes later and takes over. A systemctl over its 2 s is ended, never left to stop
    the next session's services.
  - The hand-over from the login screen: that sash-wm is another user's and has none of this.
    Switching to another person ends no session, so nothing stops.
  - Two Sash sessions of one user: each holds a shared lock on `$XDG_RUNTIME_DIR/sash-session.lock`,
    and only the last one stops the target. Another desktop of the same user keeps
    graphical-session.target: it stops only when nothing needs it, so the target has no
    `PropagatesStopTo=`, unlike the proposal.
  - Known limit: one session ending in the very moment another of the same user starts can stop the
    services of the new one.
- Other programs' units enabled for graphical-session.target now start in Sash, as in other desktops.
- Flatpak's Secret portal still needs its line in sash-portals.conf (K2, not decided).
- Tests: sash-shell/src/session_services/tests.rs (a stand-in systemd and Secret Service on private
  buses), session_end.rs (a stand-in systemctl), cast_stream.rs (`--ignored a_private_pipewire`: a
  private PipeWire that comes after the shell and goes away). Not tried with a real systemd.

### The login keyring (owner, 2026-12-27), as built

- **Once at the login** (sash-shell/src/keyring/login.rs, on the thread of the session services,
  only where they are started): the keyring the Secret Service calls `default` is opened when it
  is closed. Nothing is asked when it is open, when there is none or none made yet, or with no
  service. A service that D-Bus starts on first use is started for it only when a keyring's file
  is there.
- One `Unlock`, and its `Prompt` when there is one, both of the standard interface; never again by
  itself in that login, whatever the answer. oo7 and gnome-keyring then ask in Sash's dialog,
  KWallet in its own window: one question either way.
- A closed keyring has 2 s first (PROPOSAL): the login screen's password reaches oo7 only after it
  has started. While the session is locked it waits.
- The startup apps wait for the answer, 62 s at most from the look at the keyring (PROPOSAL). The
  desktop waits for nothing, and the question stays.
- **The words** are Sash's own for the login keyring, in two kinds (docs/design.md, "Keyring
  dialog"). oo7 sends the same question ("Unlock Keyring", one password) for a keyring that exists
  and for one that was never made, and shows both as a closed keyring. "Choose a password" is
  shown only when all of this holds (sash-shell/src/keyring/look.rs), else the usual question:
  the service's process is of `oo7-daemon.service`; no other keyring is closed; the keyring shows
  no item (oo7 shows a closed one's items); and there is no keyring's file, KWallet's included,
  in any data folder Sash or systemd names. oo7 takes any password for a keyring with nothing in
  it, so what is typed then does become its password. If it is refused all the same, the next
  question is the usual one.
- gnome-keyring says itself when a keyring is new; its words are kept, but for the one question
  Sash causes at the login. A folder named only in a drop-in of oo7's own unit is not known.
- **start-sash** sets XDG_SESSION_TYPE=wayland for what it starts. sash-wm chooses its backend by
  other signs; libseat gives logind the type when it opens the seat, and logind goes back to
  `tty` when Sash lets the seat go. In the user's systemd the four variables session_env.rs has
  always set stay until the last logout, as after any login.
- Known limits: after Cancel, oo7 0.7.3 opens the keyring for nobody until it is started again
  (issue 748). gnome-keyring asks again when an app itself wants it, in its own words.
- Tests: keyring/login/tests.rs (a stand-in service and systemd on private buses), goldens, and
  tools/vm/arch.py with the real oo7 and gnome-keyring (`keyring`, `gnome`, `login_screen`).
  KWallet only as a stand-in.

## zbus 5.19.0 with a fix of our own (RUSTSEC-2026-0724; owner, 2026-12-27), as built

- One message with a header field or a flag zbus did not know ended a program's D-Bus for good. No
  zbus 5 has the fix (looked for on 2026-12-27; 6.9.0 has it) and AccessKit needs 5, so
  `third_party/zbus` is Sash's changed copy, used for the whole tree. third_party/README.md says
  where it is from, what was changed and when to remove it.
- Unknown fields are taken out of a message when it has been received whole, before anything reads
  its header (as dbus-daemon 1.16 does when it passes one on). Everything after that is as it was:
  known fields, code 0, the second reading of the fields when descriptors came early.
- Their values are walked by Sash's own code, not by zvariant. zvariant refuses a handle with no
  descriptor and, inside a header, 32 nested arrays or structures; dbus-broker 37 passes all of
  these on, so each would still have ended the connection. Limits: the header's end, 64 containers,
  64 MiB an array. Nothing is stored. What the bytes mean (UTF-8, a path's form) is not checked.
- Tried with real buses in a sandbox of their own (dbus-daemon 1.16.6 and dbus-broker 37): the
  original was cut off by an unknown flag through both, and by every unknown field dbus-broker
  passed on; the changed copy answered after each.
- Neither bus passes on a message of an unknown type, field code 0, or a value that does not keep to
  its signature; zbus still ends the connection on those, which only a direct peer can send.
- Tests: sash-shell/tests/dbus_unknown_fields.rs, raw bytes over socket pairs, one of them through
  the shell's notification server.

## Releasing the packages (owner, 2026-12-27), as built

The pages: docs/release.md (the owner), docs/try-sash.md (a tester). Nothing real was made or used
yet: no key, no server.

- **The key** (tools/release-key.sh): a main key that only certifies, on a USB stick after the
  backup, and a signing key for 2 years, in a GnuPG home of their own
  (`~/.local/share/sash-release/gnupg`). GnuPG asks for the passphrase in the terminal: the window
  it would open is refused inside Sash. The public half is committed in packaging/arch/keyring.
- **Publishing** (tools/release.sh): only packages with the `CHECKED` mark of
  tools/check-packages.sh, one version, higher than the published one, whose `sash-keyring` holds
  the committed key. Uploads by OpenSSH's `sftp` (rsync is not needed), packages first, each under
  a hidden name; downloaded again through the web address and compared; then the list, four
  renames in a row. The last 5 versions stay.
- **oo7 alone** (tried in the Arch guest, 2026-12-27): Sash starts it, its dialog asks, sash-dm's
  login opens it. After a login that does not open it (start-sash), an app that reads a saved
  password is told there is none and nobody is asked: oo7 0.7.3 hides what a closed keyring has
  (its issue 614; the fix proposed there does not reach a keyring closed since the login). Opened
  first, everything is there. After a Cancel it cannot be opened until oo7 starts again (issue 748,
  mended there after 0.7.3). So the shell opens it at the login ("The login keyring").
- **The address** is in `~/.config/sash-release` (0600), and in the root's README.md, in the command to
  install Sash (owner, 2026-12-27). The scripts stop when it is in another file, or when the upload
  login or the secret part of a key is in any.
- **The server** (packaging/server): nginx in a container (Docker Compose, else root's podman as
  the Quadlet service `sash-repo`; the image is named in compose.yaml only), read-only, no capabilities, no log; an sftp
  account with one key, shut into the packages' folder. `setup.sh remove` takes it all away.
- **tools/repo-check.sh** looks from outside. pacman cannot tell when a server hands out an older
  signed list; this can.
- **The tester's script** (tools/get-sash.sh; owner, 2026-12-27): fetched from GitHub, never from the
  packages' server; holds the key's fingerprint (tools/check-installer.sh compares it with the
  committed key, also before each release), never an address. Asks once, shows what it will do,
  leaves pacman's questions to the person, and takes everything out again when it fails. oo7 comes
  with it; another Secret Service that is installed stays in use and nothing is added.
- **No `$arch` in the tester's `Server` line**: CachyOS may set several architectures, and there is
  only x86_64.
- Known limits: with http, updates can be held back unseen; between two of the four renames pacman
  can fail once; a line that drops exactly there leaves it so until release.sh runs again, and it
  says so.
- Tests: tools/test-release.sh (toy packages, real pacman and sshd, the pages' own commands, a stop
  at every step of an upload). compose.yaml was tried with Docker Compose on podman, not on Docker.
  The podman way was tried by hand on Debian 13 (podman 5.4.2, systemd, sshd, ufw) in a container:
  downloads from another machine, a taken port, a restart, `remove`, a container beside it.

## A new user's dock (owner, 2026-12-27), as built

- docs/arch-packages-investigation.md, question 15. With no pins file at all, the shell pins Files,
  the Terminal, Settings, Software and the default browser (sash-shell's `pins::FIRST` and
  `with_first_pins`), those that are installed, and saves them at once. It replaces the list of
  other desktops' apps that a new user got before (foot, Firefox, Nautilus, gedit and the like).
- The browser is the first installed one the mimeapps.list files name for https, else the first
  shown app that says it opens https; one that is never shown (NoDisplay) is not pinned.
- Because the list is saved at the first start, nothing joins it by itself: a browser or an app
  installed later is pinned by hand.
- A file that is there is never touched: empty, damaged, too large, unreadable or a link to
  nothing. The last two used to count as no file.
- The launcher shows the dock's pins until it has a list of its own, as before.
- Known limit: somebody from an earlier version who never pinned or moved anything has no file
  either, and gets the new list once.
- Tests: `a_new_user_gets_the_first_pins` (made-up homes and apps), `a_new_users_dock` (goldens
  `dock-first-dark-x1` and `dock-first-light-x1`).

## The default wallpaper (owner, 2026-12-27), as built

- Two files in /usr/share/backgrounds/sash (data/backgrounds, in `sash-core` and
  tools/install-sash.sh), shown while no wallpaper is chosen, each swappable by itself:
  default-light.jpg on the desktop in the light appearance; default-dark.jpg on the desktop in the
  dark one, and on the lock and login screens in both. White text is 1.1 to 1.4 to 1 on the light
  one and at least 5.3 to 1 on the dark one. tools/wallpapers.py draws both.
- `sash_ui::wallpaper::Defaults` names them; only the programs' main code uses the installed ones.
  sash-wm never opens them. A missing or broken one gives its own appearance's gradient; the user is
  told nothing.
- They load like a chosen picture: the same loader, caps and thread, and the login waits as long. A
  change of appearance keeps the picture shown until the other is there. Each display of another
  size gets its own, cut to its shape (sash-shell's `shell/default_wallpaper.rs`).
- The desktop never keeps the other appearance's picture. The lock screen's is always ready, as a
  preset's own is: in dark it is the desktop's (one copy), in light its own. When the appearance
  changes the dark picture passes between the two, so it is not decoded again and a lock never
  shows the light one.
- Nothing is copied to the login screen's shared folder for them: it opens default-dark.jpg itself,
  and the picture that rises off the desktop is made the same way. A preset whose picture is the
  desktop's, blurred or not, has the dark one.
- Settings: one tile "Default", which shows what the desktop shows. The two files are listed too,
  "Ribbons, light" and "Ribbons, dark": without that nobody could have one of them in both
  appearances.
- Measured at 5120 x 1440 (release build, headless): the shell's own memory is 3.5 MiB with no
  picture, 34 MiB in the dark appearance and 62 MiB in the light one (the lock screen's picture kept
  as well, 28 MiB: decoding it when the screen locks would make the lock screen a quarter of a
  second late). The desktop's picture is there after 0.25 s, the lock screen's after 0.31 s.
- At 5120 x 1440 a quarter of the picture is cut at the top and a quarter at the bottom.
- Known limits, both older: a chosen wallpaper is made for the main display's size only, so a
  display of another size shows the gradient; so does a lock preset with a blurred picture there.
- Found on the way: a renderer built again after a lost context kept the glass made in the old one,
  so a still panel's glass was black until something moved below it. The blur cache now belongs to
  its context (`gpu_glass_after_a_new_renderer`).
- Tests: sash-wm's `first_wallpaper`, the login screen's
  `the_default_picture_is_for_who_shares_none`, Settings' `the_default_tile_follows_the_appearance`
  and `the_defaults_can_be_chosen_for_good`, and sash-shell's `default_picture` (the shipped files;
  SASH_LOOK_OUT writes the login screen on them and prints the contrast of its texts).

## The accent on the lock and login screens, and a look chosen live (owner, 2026-12-28), as built

- The accent was shared with the login screen and checked there already, but every `LockScreen` was
  made with the dark theme's default accent, on the lock screen too: both were always teal.
  `LockScreen::set_accent` now gives it the chosen one, always the dark value: the lock screen when
  it locks and when the setting changes while it is locked, the login screen for the person chosen
  and again when another is picked, the other displays' clocks and the picture that rises off the
  desktop as well. None shared, or one there is no such thing as: teal.
- What is drawn in it is in docs/design.md ("LOCK SCREEN"). The clock view has nothing in the
  accent, so nothing changes colour from the login screen to the desktop.
- The dock's network, sound and power picture has the theme's colours in it and was made again only
  when the clock turned; `Dock::set_theme` makes it at once. A menu or a name open over the dock
  when the look changes closes, as the volume indicator does; the emoji picker's skin tones and
  label too, and its text follows the font's size.
- Tests: sash-shell's `live_look` (six changes, four things open: every pixel as in a shell that
  started with the look), `the_accent_follows_the_setting`, `the_accent_is_the_chosen_persons`,
  `every_accent_is_drawn_and_can_be_read` (words 4.5:1, the ring 3:1 on the glass and the plain
  colours, for every accent), and tools/vm/login.py's `the_accent`.
- Known limits: over a picture the ring's contrast is not known. The questions that cover the whole
  screen, the screenshot card and the switchers keep the look they opened in.

## Update everything in Settings (owner, 2026-12-28), as built

- docs/arch-packages-investigation.md, part 6 and step 5. Settings > Updates on Arch updates the
  whole system, Sash with it. `sash-settings/src/system_update.rs` asks and reads (no root code, no
  new crate); `app/updates.rs` is the page. There is no update of Sash alone, no check in the
  background and no Cancel.
- Looking: `checkupdates` (pacman-contrib, and fakeroot, which that only suggests; sash-core depends on both,
  owner, 2026-12-28; pacman-contrib's paccache.timer stays off) when the page opens, at most once
  an hour, and with Check again, into `~/.cache/sash/updates` (0700). The system's lists are never
  touched. Then `pacman -Sup` on that copy: the list, its size, what is new and what takes another
  package's place, and whether something installed would no longer fit.
- Updating: `StartUnit` on the system bus, for `sash-update.service` only, with polkit allowed to
  ask. The unit (data/systemd, never enabled) runs one fixed `pacman -Syu --noconfirm`. It prints
  in English to /run/sash-update/output; that folder comes from data/tmpfiles.d, because systemd
  opens the output before it makes a unit's own RuntimeDirectory. If the unit has to stop, pacman
  gets SIGINT and finishes the package it is at.
- Settings follows the unit's state and that file twice a second, only while the page shows. A
  Settings opened later finds the update where it is, or how it ended (until the next start of the
  computer).
- pacman's questions, with `--noconfirm`: a conflict and a package that no longer fits are answered
  No, and pacman stops before it changes anything. Settings knows the second beforehand and then
  offers no button. A conflict it learns from the update itself (`pacman --print` leaves conflicts
  with installed packages out), so it is said after the password; nothing was changed then. A replacement is answered Yes, Arch's own default; the list names
  what goes. A package held back in pacman.conf that something else needs would be Yes too: such
  an update is not offered. A new key is fetched, but trusted only if the system's keys vouch for
  it. Several providers: the first, as pacman proposes.
- An update that would break Sash (a library it was not built for) is said as "Sash has to be updated
  first", to wait a day or two.
- Another pacman's lock is found before the password is asked for, and never removed.
- "Restart to finish": the running kernel's modules are gone, or a kernel, systemd, glibc, dbus,
  microcode or graphics driver was among the packages. "Log out to finish": the running sash-wm was
  replaced on the disk, also by an update in a terminal.
- Sash from tools/install-sash.sh: said so, and the button updates the rest. No pacman: the page as
  before. No unit, or (only from source) no pacman-contrib or fakeroot: what to type, and no button;
  tools/install-sash.sh says it too and installs neither.
- The password prompt needs an account polkit counts as an administrator (group `wheel` on Arch),
  and polkit from before the last start of the computer: its helper's socket starts then. Where polkit
  came with Sash (a bare Arch, no desktop before), every password prompt is refused until the first
  restart, or until `systemctl start polkit-agent-helper.socket`. tools/get-sash.sh starts it once
  after installing (owner, 2026-12-28), never enables it, and says to restart when that fails; the
  packages' install scripts and tools/install-sash.sh start nothing. Who installed by hand is told
  "Restart the computer first": said only after a refusal, when the unit is installed, its socket
  is not there and the helper is not setuid (polkit 126). Settings is
  a unit of the user's systemd, so polkit looks for the prompt in the user's first login: with an
  older login open elsewhere nobody is asked, and Settings says so. systemd waits 25 s for the
  password, then the start is forgotten: said too. The prompt stays open; a password typed there
  late is remembered, so pressing the button again starts at once.
- Known limits: the prompt has systemd's own words; polkit remembers the password a few minutes;
  pacman's text is read, so a new pacman may word something this does not know (then "The system
  could not be updated", with the details); a mirror that failed before another answered may be
  named as well when the lists cannot be fetched.
- The prompt and an older login (not built, for the owner). Apps run in scopes of the user's systemd
  (`sashapps.slice`), which belong to no login. polkit then takes the login logind calls the user's
  `Display`, normally the oldest one, and looks for an agent there; Sash's agent is registered for
  the login the shell runs in. With an older one open (a text console, ssh) every prompt an app of
  Sash's needs is refused at once. Seen in the Arch guest; it goes away when the other login ends and
  logind chooses again. Possible fixes, none tried:
  1. The shell registers its agent for the user's `Display` login too when that is another one, and
     follows logind's changes. It covers every app. polkit should allow it for the same user, but
     prompts for programs of the other login would then come to Sash as well, and it fails where
     that login has an agent of its own.
  2. Settings asks the shell to start the update: the shell is in the login itself. Small, but only
     for this page, and another request to guard.
  3. Apps in the login's own scope instead of `sashapps.slice`: gives up "Keep the desktop smooth".
  The first looks best; it needs a test with both logins and with another desktop in the older one.
- Tests: sash-settings' `system_update` (stand-in programs in a scratch folder, a stand-in systemd
  on a private bus) and `look` (`updating_the_system`, `what_the_system_update_says`, seven
  goldens); in the Arch guest `tools/vm/arch.py`, runs "settings", "button" (a new
  install, and an update that brings a new kernel), "updated" (from the version before), "bare"
  (polkit came with Sash: the button at once) and "hand" (the same with pacman by hand: a restart
  first). tools/test-release.sh runs the script with a stand-in for systemctl.

## The firewall switch (owner, 2026-12-28), as built

- docs/firewall-investigation.md, steps 1 to 3. Settings > Privacy and security > Firewall switches
  the firewall the computer has (ufw, firewalld), and Sash's own rules only where there is neither.
  `sash-settings/src/firewall.rs` reads and asks, `app/firewall.rs` is the row, `systemd.rs` the
  asking it shares with "Update everything". No root code, no new crate.
- What is on is read from systemd each time the page opens and after each press: enabled (after a
  restart), active (now), failed. ufw is on only when its service is active and `ENABLED=yes` in its
  own ufw.conf. nftables', iptables' and ip6tables' services count when enabled: nftables' ends once
  its rules are loaded.
- Which one: the one that is on or starts with the computer; else ufw when it is set up; else
  firewalld; else ufw; else Sash's. A person's own rules: said, no switch. Two on: a switch only
  when one of them is Sash's, and it turns off only that.
- On: EnableUnitFiles, Reload, StartUnit, then read back. If it does not start, it is not left
  enabled. Off: DisableUnitFiles, Reload, StopUnit. Enabling first: polkit's yes to it holds for the
  rest, so there is one password.
- ufw's own switch may be written only by ufw as root. `sash-ufw.service` (never enabled) runs
  `ufw --force enable`, and is started only when that switch is off. Turning ufw off in Settings
  stops and disables its service and leaves `ENABLED=yes` and every rule.
- Sash's rules: `/usr/lib/sash/firewall.nft`, one table, `inet sash_firewall`, one chain (input,
  drop). In: answers, the computer itself, ping and ICMPv6, IGMP, addresses (DHCP, DHCPv6), names of
  printers sent to everyone (mDNS), and addresses and names for the hotspot, virtual machines and
  containers. Nothing about what passes through, and no other table is named.
- `sash-firewall.service` steps aside at the computer's start when firewalld, nftables, iptables or
  ip6tables starts too, or ufw with its own switch on. Until that start both run: more is blocked,
  not less. `sash-core` depends on `nftables`. Install scripts enable and start nothing.
- Removing Sash while its firewall is on: `get-sash.sh --remove` stops and says so. By hand the
  rules stay until the next start and systemd's link in /etc stays behind, so it would come on again
  with a new install; docs/try-sash.md says to switch it off first.
- The hotspot and ufw: proved in the guest. With ufw on, a device on NetworkManager's shared
  connection gets no address, no names and no way through: NetworkManager accepts them in a table of
  its own, and ufw drops them in another. With no firewall, Sash's rules or firewalld all three work.
  Settings says so under the hotspot's switch, only while ufw is on. Not fixed by Sash: that needs
  either rules in the person's ufw (three of them, for the Wi-Fi card) or `firewall-backend=iptables`
  for NetworkManager, a system-wide file that puts its rules beside ufw's. Both work in the guest;
  the choice is the owner's.
- Known limits: rules loaded by hand, or by `ufw enable` with its service off, cannot be seen without
  root (the row then says off); a change made elsewhere while the page is open shows at the next
  visit; polkit remembers the password a few minutes for the same Settings; closing Settings while it
  asks can leave a firewall enabled and not started, which the row says; ports published by
  containers that run as root stay reachable; the lines that make Sash's rules step aside know
  Arch's links (multi-user.target).
- Tests: sash-settings' `firewall` (a stand-in systemd on a private bus, made-up files), `look` and
  `network`; in the Arch guest `tools/vm/arch.py`, runs "firewall-rules" and "firewall".
  Seen there: one password for each press; cancelled, wrong or later than 25 s changes nothing.
- Arch locks an account for ten minutes after three wrong passwords, and a cancelled password prompt
  counted as one: fixed in "A password prompt nobody answers".

## A password prompt nobody answers (owner, 2026-12-28), as built

- The fault: polkit's helper ran PAM from the moment the prompt opened. When the prompt closed, PAM
  got no answer, called that a failure, and pam_faillock counted a wrong password; three lock the
  account for ten minutes. The helper that systemd starts runs as root, so it cannot be stopped.
  Before polkit 127 Sash killed its own helper, so there only the shell ending counted.
- Now the agent (sash-shell/src/polkit) shows the field itself and starts the helper with the first
  answer. Cancel, Escape, an app or the shell that ends, the 25 s, another user picked: PAM never
  hears of them. Each password is one conversation and is counted as before, the empty one too.
- The password goes only to a hidden question with "password" in it; any other question of PAM's
  (a code, a name) is shown in PAM's words, and the password waits for its own.
- A password handed over is looked at to the end, also when the prompt closes meanwhile: the helper
  Sash started itself (before polkit 127) is no longer killed then.
- PAM's words now come with the answer ("10 minutes left to unlock") and are not written over by
  "That did not work".
- systemd's services wait 25 s for polkit and tell nobody when they stop, so polkit sends no
  CancelAuthentication. When the process that asked is systemd's (its name in /proc), the agent ends
  the request itself after 24 s and the prompt says so, with Close only (PROPOSAL). It does not
  vanish: the rest of a password would be typed into the window below.
  Settings then says "the password was not given" instead of naming the 25 seconds.
- Known limits: a module that acts before it asks (a fingerprint reader, a security key) starts only
  when Authenticate is pressed; Cancel at a second question, after a password was given, still counts.
- The lock screen starts PAM only with a password that is not empty, and sash-dm ends an attempt
  nobody answered before PAM can count it: both were right. Settings' "Show all files" asks through
  the same agent.
- Tests: sash-shell's `polkit` and `look`; in the Arch guest `tools/vm/arch.py`, run "prompt", which
  prints what pam_faillock counts for each way a prompt can end.

## The countdown before leaving (owner, 2027-01-02), as built

- Restart, Shut down and Log out ask nothing any more: a countdown of 5 s covers the active
  display with the desktop blurred behind it ("LEAVING: THE COUNTDOWN" in docs/design.md). It
  replaces the launcher footer's question and the one in the dock menu's rows. The lock and
  login screens keep theirs.
- `sash-shell/src/countdown.rs` is the card, `shell/countdown.rs` its surface and what it ends
  in. The time left is read from the clock at every look, never counted in timers, so a timer
  left from an earlier countdown cannot end a later one. It is taken away before it acts, so it
  acts once.
- One at a time; a lock, sleep or the compositor closing its surface stops it, and the shell
  takes a new build only after it. Log out then goes on as before: the apps are asked to close
  and "Log out with unsaved work?" names those that stay.
- Nothing is drawn but the words, once a second.
- Known limits: only the active display is covered; restarting and shutting down ask no app
  to save first (as before); nothing is said when logind refuses (as before).
- Tests: `countdown` in sash-shell, `the_countdown` (goldens), sash-wm's `tests::account_menu`
  with a stand-in for the computer. Not tried: a real restart, shut down or log out.

## Window gaps and corners, step 1: sash-wm (owner, 2027-01-02), as built

- Two settings, `windows.gaps` and `windows.corners`, each none, small, normal or large
  (docs/design.md, "Gaps"; the plan is docs/window-gaps-investigation.md). Names and "for all
  displays at once" are PROPOSAL. Only Settings may change them. Settings has no row for them
  yet: that is step 2.
- The sizes are in sash-theme (`WindowGaps`, `WindowCorners`). `Sash::apply_window_look` sets both on
  every workspace of every display. A gaps change sends each window its new size once; cells
  and dividers never move. A corners change sends nothing.
- A square window keeps a shape (`MonitorLayout::shape`): the blur, the mask and the outline
  follow it. Without one, glass had no blur at radius 0. Only fullscreen has none.
- A cut-off corner inside a tile's cell counts as the gap (`gap_owner`): a press reaches nothing,
  a drop goes to the tile. Nothing counts as a gap on a fixed-size fullscreen window's backdrop.
- Rounding: a client's buffer can be 4 px off its frame with large gaps at 1.5, and 3 px with
  normal ones. `FILL_SLACK` was 2, which could leave a thin seam; it is 4.
- Recordings hold the radius too, and a replay follows both when they change.
- The debug overrides win over the settings, one by one, in debug builds only.
- Tests: `tests::window_look`, `gaps`, `dnd`, `scale`, `replay`, the goldens `look-*` in
  `fixtures/rounded`, and on the GPU `gpu_rounded_corners_match_the_cpu_reference` (all four radii),
  `gpu_a_corners_change_redraws` and `gpu_square_glass_is_blurred_to_its_corner`.
- Not tried on a real screen.
