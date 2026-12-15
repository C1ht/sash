# GPU drawing for sash-ui apps: investigation (2026-12-15)

The owner asked whether the shell and the sash-ui apps can draw on the GPU, so the
whole system feels as responsive as possible, and whether other apps do too. This is
an investigation: measurements and options, nothing built. The rule it would change is
M17's "CPU drawing with tiny-skia into wl_shm ... GPU drawing is a recorded option
only" (CLAUDE.md, "Shell and sash-ui (M17, owner, after M16)").

Measured on the development machine: AMD Ryzen 7 7700X (16 threads), NVIDIA GeForce
RTX 4070 (proprietary driver), release builds, throwaway crates outside the
repository (the scratchpad), two or three runs each; nothing shown on the screen.

## 1. Other apps

Other apps already decide for themselves, and most draw on the GPU: Firefox, Chromium,
GTK 4, Qt Quick, games and video players render with OpenGL or Vulkan and hand sash-wm
GPU buffers through linux-dmabuf (built in M8, version 5). sash-wm composites them on
the GPU without a copy. Nothing in Sash stops them, and nothing needs building for them.

What would help them further is explicit sync (wp_linux_drm_syncobj_v1), which matters
most on NVIDIA. CLAUDE.md keeps it for a decision at the first bare-metal run (M9
stage C); it is not built. It is a separate question.

## 2. Where time goes today for a sash-ui app

A key press or pointer move reaches the app; the app draws only what changed (per-widget
damage) with tiny-skia on one core into a shared-memory buffer; sash-wm copies the
changed rectangles to the GPU (shm upload) and composites; the screen shows it at the
next refresh. Idle is 0 frames.

**Drawing (CPU, the real apps, this run):**

| Surface | Size (px) | Full redraw p50 / p99 | A hover: damage only, p50 / p95 |
|---|---|---|---|
| Settings window, scale 1 | 1220x980 | 1.7-1.9 / 1.7-2.1 ms | 0.4 / 0.9-1.0 ms |
| Settings window, scale 2 | 2440x1960 | 5.5-6.2 / 5.7-6.5 ms | 0.07 / 1.3 ms |
| Settings maximized, 3440x1440 screen | 3414x1294 | 2.0 / 2.0-2.1 ms | 0.001 / 0.6 ms |
| Settings maximized, 5120x1440 screen | 4994x1294 | 2.2 / 2.7-2.9 ms | 0.001 / 0.4 ms |
| Launcher, scale 1 | 843x712 | 0.56 / 0.6-1.0 ms | 0.16 / 0.3 ms |
| Launcher, scale 2 | 1686x1424 | 1.6 / 1.8-2.1 ms | 0 / 0.8 ms |
| Dock, scale 1 | 504x97 | 0.28 / 0.30 ms | 0.23 / 0.4 ms |
| Dock, scale 2 | 1008x194 | 1.0 / 1.0 ms | 0 / 0.44 ms |

**The copy to the GPU in sash-wm** (measured in M17 E1, headless NVIDIA): a 64x64
change about 0.04 ms whatever the window size; a full 5120x1440 buffer 3.7 ms p50,
5.3 ms p95.

What this means:
- Small changes (hover, a click, typing a character) cost well under 1 ms on the CPU
  and about 0.04 ms to copy. The GPU would not make them faster: the time a person feels
  is the wait for the next refresh (up to 16.7 ms at 60 Hz, 4.2 ms at 240 Hz), the same
  on CPU and GPU.
- Big changes are where the CPU shows: a whole window redrawn every frame (scrolling a
  long page, resizing, an animation across the window), most of all at scale 2 and on
  a maximized window. Settings at scale 2 takes about 6 ms per full frame; a full-screen
  surface at 5120x1440 then costs another 3.7-5.3 ms to copy. That fits 60 Hz (16.7 ms)
  but not 144 Hz (6.9 ms) or 240 Hz (4.2 ms): frames would drop while scrolling.

## 3. What GPU drawing costs each app

A GPU context per process, measured on this NVIDIA driver (headless, a context, one
clear, waited for; "private" is memory only that process holds, the rest is the shared
driver libraries):

| Stack | Start-up to the first frame | Private memory | Resident (incl. shared) |
|---|---|---|---|
| EGL + OpenGL ES 2 (as sash-wm draws) | 47-49 ms (75-79 ms cold) | +20 MB (+32 MB cold) | +120 MB |
| wgpu 31 on Vulkan | 81-91 ms (211 ms cold) | +126 MB | +156 MB |
| wgpu 31 on GL (headless) | failed on this driver (device lost) | | |

- **Launching gets slower.** Every app pays the start-up once per launch: about
  50 ms with EGL, 80-90 ms with wgpu (more the first time after boot). Opening Settings
  or Files would take that much longer.
- **Memory.** The shell plus Settings, Files and an editor open: about 80 MB with EGL
  (4 x 20), about 500 MB with wgpu on Vulkan (4 x 126), on NVIDIA. Mesa (AMD, Intel)
  is usually far smaller (Mozilla measured about 7 MB per GL context, M16), not
  measured here.
- **A drawing library is needed on top.** EGL gives a context, not rounded rectangles,
  text, icons or blur. Candidates: femtovg (OpenGL ES; paths, text atlas), vello (wgpu
  compute; all of the above, large), or sash-ui's own small GL renderer (rectangles,
  rounded masks, an icon and glyph atlas: what sash-wm already does for windows). Each
  is weeks of work and needs every golden redone (GPU output is not byte-identical to
  the CPU reference).
- **New crates and licences** (to approve): khronos-egl or glutin (MIT/Apache), a GL
  loader (glow, MIT/Apache) or wgpu (MIT/Apache, about 87 crates in its tree, 7 MB
  added to a release binary measured here), plus femtovg or vello. wayland-egl would
  force the C libwayland-client into sash-ui; drawing into a GBM buffer and handing it
  over through linux-dmabuf avoids that.
- **Software rendering.** In the test VM (virtio-gpu, Mesa llvmpipe) a GPU app draws on
  the CPU through llvmpipe, usually slower than tiny-skia. A fallback to tiny-skia would
  stay, so both paths must be kept.

## 4. Options

| Option | Feels faster where | Cost | New crates |
|---|---|---|---|
| A. GPU drawing for every sash-ui app (EGL + own renderer or femtovg) | Scrolling and animating large windows at high refresh and scale 2 | +50 ms per app launch, +20 MB per app (NVIDIA), two renderers to keep, all goldens twice, weeks | yes |
| B. GPU only for surfaces that redraw whole each frame (large scrolling views, animations), CPU for the rest | the same as A, for the cases that need it | as A, plus the switch-over logic | yes |
| C. Faster CPU path, no GPU: draw a large damage region on several cores (tiles over 16 threads); scrolling by moving the existing pixels and drawing only the new strip; pre-scaled icon caches | Scrolling and resizing: the new strip is a few rows, so both the draw and sash-wm's copy shrink to a fraction | days; no memory or launch cost; goldens unchanged | none |
| D. Make opening apps instant: keep Settings and Files started in the background after login, shown on request | Opening apps (the most noticeable wait) | memory of those apps while hidden; a change to the one-instance start rule | none |
| E. Compositor timing: render each frame as late as safely possible before the refresh, so new input makes it into that frame | Everything, every app (also Firefox and games) | days, measured on hardware (DRM) | none |

## 5. Recommendation

Not GPU drawing for every app now. On this machine the CPU already draws ordinary
changes in under a millisecond, so a GPU would not make clicks, typing or hovering feel
faster; it would make every app launch about 50 ms slower and cost memory per app.

Instead, in this order:
1. **C, scrolling by copying pixels and multi-core drawing of large damage**: the one
   place the CPU path is too slow (full-window redraws at high refresh and scale 2),
   fixed without new crates.
2. **E, the compositor's frame timing** on the real hardware: it shortens the delay from
   input to the screen for every app, Sash's and others'.
3. **D, opening apps faster**, if the owner wants it (it changes how apps are started).
4. **B (GPU for large animated surfaces)** only if, after 1, a measured case still drops
   frames at the owner's refresh rate.

Questions for the owner:
- Which refresh rates and scales do the monitors run at (60 Hz or higher; scale 1 or
  2)? The case for the GPU depends on it.
- Go ahead with C (then E), or GPU drawing (A or B) anyway?
- D: keep apps started in the background for instant opening, yes or no?
