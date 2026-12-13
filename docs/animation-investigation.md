# Animations: investigation and proposal

Status: investigation only (2026-12-10). No code. The owner asked for animations "on
pretty much all of" windows, tiling, snapping, floating, the launcher and the dock, and
left the choices to this report. Every value below is a proposal: docs/design.md has no
motion values, and none goes into code before the owner adds them there.

## Where Sash stands

- sash-wm animates nothing. A layout change moves every window to its new rectangle in
  the next frame; a window appears on its first buffer and disappears on unmap; layer
  surfaces (the launcher, the dock) appear and vanish in one frame.
- sash-ui has one tween (`sash-ui/src/anim.rs`): 180 ms (`theme::ANIMATION_MS`, "about
  180 ms", owner M16), ease-out cubic, logical state changes at once, a change during a
  tween starts from the drawn value. Only the focus ring uses it today.
- Cost headroom, measured on the owner's hardware (stage C log 2026-12-10, debug build of
  sash-wm, 5120x1440 at 240 Hz, NVIDIA): all frames p50 0.46 ms, p99 1.1 ms; frames while
  a window was dragged (the closest thing to an animation today: one window redrawn at a
  new place every frame, 1647 frames in 7.6 s) p50 0.40 ms, p95 0.61 ms, p99 0.86 ms,
  max 2.2 ms. The budget at 240 Hz is 4.17 ms.

## The rules every animation keeps

1. **Logical state never waits.** The layout, focus, keyboard target, hit-testing and
   configures change at once; only what is drawn follows. A click during an animation
   acts on the final layout (the drawn window may still be on its way for at most one
   duration). Input never waits for, or is dropped by, an animation.
2. **Interruptible.** A change during an animation starts from the drawn value towards
   the new target (as sash-ui already does); nothing jumps.
3. **Pointer-driven changes are never animated.** A drag, an interactive resize and a
   tiled split drag follow the pointer exactly, as now. The release (snap, drop into a
   tile) animates from where the window was dropped.
4. **Idle is 0 frames.** Frames are requested only while something animates; then the
   frame clock stops again (the existing tests for idle frames keep passing).
5. **Fake time in tests.** One animation clock per compositor, set by the tests; replays
   run with animations off (snapshots compare logical state, so nothing changes there).
6. **The cursor is untouched.** The hardware cursor plane and pointer frames keep their
   rules; animations only add normal frames.
7. **Off switch.** Animations off draws every change at its end state at once. The
   closed settings list has "effect toggles" (the dim is one); "animations" would be a
   second toggle there. Question 1 for the owner.
8. **Fullscreen and direct scan-out.** A fullscreen window that can be scanned out is
   not animated while it is fullscreen (entering and leaving fullscreen is one quick
   fade of the backdrop only), so games and video keep their path.

## What animates (proposal)

| Change | How it looks | Duration (proposed) | Where it is drawn |
|---|---|---|---|
| A window opens (tiled or floating) | fades in from 0 and grows from 95% of its size around its centre; neighbours slide and resize to make room | 233 ms | sash-wm |
| A window closes | its last picture fades out and shrinks to 95%; neighbours take the space with a slide | 144 ms | sash-wm (a snapshot, see below) |
| Tiling layout changes (a split, close, swap, resize by key, tile-all, a dropped tile, the shrink rule) | every moved tile slides from its drawn rectangle to the new one | 233 ms | sash-wm |
| Floating <-> tiled (mod+F, float-all, tile-all) | the window slides and resizes between its tile and its floating rectangle | 233 ms | sash-wm |
| Snap, maximize, restore (keys, buttons, a drop on a zone) | slides and resizes to the zone; restore goes back the same way | 233 ms | sash-wm |
| Keyboard move and resize (34 px steps) | a short slide per step | 89 ms | sash-wm |
| Snap preview appearing, moving between zones | fades in; moves between zones with a slide | 89 ms | sash-wm |
| Focus change | bar tone, title weight and outline, and the dim cross-fade | 144 ms | sash-wm |
| Fullscreen on/off | the backdrop fades; the window jumps (rule 8) | 144 ms | sash-wm |
| Minimize / restore from the dock | shrinks and fades towards its dock icon / grows back from it | 233 ms | sash-wm, with the icon's position from sash-shell (step 5) |
| The launcher opens | fades in, grows from 95% and rises 13 px from the dock's side | 144 ms | sash-wm (the shell draws it once) |
| The launcher closes | fades out and sinks 13 px | 89 ms | sash-wm (a snapshot) |
| Dock: running indicator (none, dot, pill), a new app appearing, a minimized window's badge | the dot grows into the pill; new icons slide in | 144 ms | sash-shell (sash-ui's tween) |
| Launcher contents: page switch (Pinned / All apps), Power row, search results | cross-fade | 144 ms | sash-shell (sash-ui's tween) |
| Settings: pickers, switches | the existing tween | 144 ms | sash-settings |

Durations come from the Fibonacci scale the design already uses for sizes (89, 144,
233 ms): 89 for small direct feedback, 144 for things that appear and go, 233 for things
that travel. sash-ui's 180 ms would become 144 so the shell and the compositor agree.

**Easing:** one curve, ease-out (cubic-bezier 0.2, 0, 0, 1: fast start, long gentle
stop) for everything that appears or travels; closing uses ease-in on opacity only, so a
closed window gets out of the way at once. No springs and no overshoot (they would need
one more set of values and make interruption harder to keep exact).

## The hard parts and the proposed answers

### 1. A window changes size during an animation

The client draws at the new size only after its configure, a frame or more later, and
draws nothing in between. Options:

| Option | Looks | Cost | Notes |
|---|---|---|---|
| A. Draw the newest buffer scaled to the drawn rectangle | the content stretches a little for at most 233 ms, then is sharp | one scaled draw (a Smithay `RescaleRenderElement` around the existing masked surface) | what most compositors do; text is soft only while moving |
| B. Draw the newest buffer unscaled, clipped to the drawn rectangle | no stretching, but empty or cut-off edges while growing | none | the current rule for resizes without animation (M3) |
| C. Snapshot the old picture and cross-fade to the new one | smoothest | a texture per moving window (5120x1440 RGBA is 29 MB) and two draws | best looking, most memory |

**Proposal: A**, with the frame (outline, bar, dim, rounded mask) always drawn at the
drawn rectangle from the same shape code, so corners and the hairline stay exact while
the content stretches. The bar's title and buttons are not stretched: they are drawn by
sash-wm at the drawn size. C can come later if A looks poor by eye on the hardware.

### 2. A closed window has no buffer

When a window closes, its client destroys the surface and Smithay drops its textures in
the same dispatch. **Proposal:** when a mapped window is about to be unmapped or
destroyed, sash-wm renders it once into an offscreen texture (the same offscreen path as
the debug capture, but kept on the GPU, never read back) and animates that. Limits
(constants): at most 8 closing snapshots at once, each dropped when its animation ends
or at once if the renderer is rebuilt. The same snapshot serves the launcher closing.
The snapshot holds window contents in GPU memory for at most 144 ms; it is never read
back, written to disk, recorded or captured by the debug recorder (the leak tests get a
case).

### 3. Hit-testing while things move

By rule 1, hit-testing uses the final rectangles. A click on a window that is still
sliding hits where it is going, not where it is drawn. With 233 ms this is rarely
noticed; the alternative (hit-testing the drawn rectangle) would make input depend on
time and break the replay harness. **Proposal:** final rectangles, recorded as known
behaviour.

### 4. The launcher: compositor-side, not client-side

The shell draws on the CPU: one full draw of the launcher is about 7 ms in release and
13 ms in a debug build with optimised dependencies (measured 2026-12-10). Animating it
client-side would mean a redraw and an upload every frame, far over the 4.17 ms budget.
**Proposal:** the shell draws the launcher once; sash-wm animates the texture (opacity,
scale, offset). sash-wm knows which layer surface is the launcher through
`sash_shell_v1`'s dismiss grab (only the privileged shell can set it), never by the
namespace string alone. The dock's small changes stay client-side (damage-limited, a
few hundred pixels).

### 5. Minimize towards the dock icon

sash-wm does not know where an app's icon sits in the dock. **Proposal:** a new request
in `sash_shell_v1` (privileged, versioned XML, fuzzed like the rest): the shell reports
each window's icon rectangle in dock-surface coordinates when the dock lays out. Without
it, minimize shrinks towards the dock's centre. This is a protocol change and goes to
the owner with step 5.

### 6. Cost and limits

- A frame during an animation costs about what a frame during a drag costs today: one
  textured draw per moving window plus its frame, measured above at p99 0.86 ms on the
  hardware. Ten windows sliding at once (tile-all) is the worst case to measure in
  step 1 (headless GPU, release, 5120x1440 and 3440x1440, p50/p95/p99, the same bench
  as M15b and M18), against the 4.17 ms budget.
- Damage: a moving window damages its old and new drawn rectangle each frame, so the
  whole area under it is redrawn; nothing else changes.
- Configures go out at once (rule 1); clients see no difference except that the drawn
  window reaches the new place over 233 ms.
- No extra memory except the closing snapshots (at most 8, bounded).

## What is deliberately left out

- Workspace switching (no workspaces yet), blur and shadows (D9), and motion inside
  apps' own content.
- Animated wallpaper; spring physics; per-animation settings (one toggle at most).
- Animating a fullscreen window that is scanned out (rule 8).

## Plan, smallest steps first (each with a report and a STOP)

1. **The clock and window geometry.** An animation clock in sash-wm (fake in tests);
   drawn rectangles that follow the layout's rectangles; the scaled draw (option A);
   tiling changes, floating/tiled, snap, maximize and restore, keyboard steps; frames
   only while animating. Tests: fake-time unit tests (start, middle, end, interruption,
   retargeting from the drawn value), idle 0 frames after the end, logical state and
   configures unchanged by animation (every existing test runs with animations on and
   with them off), replays unchanged, goldens of a half-way frame at scales 1, 1.5, 2;
   the 10-window bench. The off switch as a debug value until question 1 is answered.
2. **Open and close.** The opening fade and grow; the closing snapshot with its limits
   and the leak test; neighbours sliding.
3. **Focus and the snap preview.** The bar/outline/dim cross-fade; the preview fade and
   slide.
4. **The launcher.** The compositor-side open and close; contents cross-fades and the
   dock indicators in sash-shell with the tween at 144 ms.
5. **Minimize.** The dock icon rectangles in `sash_shell_v1` (owner approval of the
   protocol change first), then the minimize and restore animation.

## Questions for the owner

1. Is "animations" (on by default) allowed as a second effect toggle on the closed
   settings list, next to the dim? Until then it is a debug-only switch.
2. The durations (89, 144, 233 ms) and the one easing curve go into docs/design.md as a
   "Motion" section, and sash-ui's 180 ms becomes 144 ms. Approve or change.
3. Option A (scaled content) for windows changing size, judged by eye on the hardware
   after step 1, with C (cross-fade) as the fallback.
4. Hit-testing uses the final rectangles during an animation (known behaviour).
5. Step 5's protocol change (dock icon rectangles in `sash_shell_v1`).
