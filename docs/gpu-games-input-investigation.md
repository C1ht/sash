# GPU, games and input (investigation, 2026-12-16)

An investigation of explicit sync, the parts of gaming that other work does not cover,
and the input gaps (settings, gestures, laptops, input methods). For each item: the
options, what Smithay 0.7.0 gives, the risks, a recommendation, the tests and a rough
size. Docs only, with no code.

Nothing here was run on the real display or on a DRM device, and no device node was
opened. Each claim is labelled with where it comes from:

- **[code]**: read in sash-wm, sash-shell or sash-settings as they stand in the
  working tree.
- **[smithay]**: read in the Smithay 0.7.0, drm 0.14.1 or wayland-protocols 0.32.13
  sources in the cargo registry.
- **[measured]**: a number already recorded in docs/plan.md.
- **[unverified]**: from general knowledge. It was not fetched or checked here and
  must be confirmed before it is relied on. This covers driver and kernel versions
  and Debian package versions.

Other agents already cover these, so they are not repeated here: pointer constraints,
relative pointer, VRR (docs/display-workspaces-investigation.md, section 4) and
workspaces.

Hardware notes:

- The owner's host reports the NVIDIA open kernel module 620.85.02 and two DRM cards
  (`card1`, `card2`) with two render nodes **[code: /proc and /dev listing only]**.
- docs/m8-investigation.md was written against driver 615 and one GPU.
- With two cards, the import device for syncobj, the dmabuf main device and the
  scan-out node must all be the GPU that drives the monitor. Today that comes from
  EGL's device for the display (dmabuf.rs, `offer`). Confirming the pick is a
  hardware-run item.

---

## 1. Explicit sync (wp_linux_drm_syncobj_v1)

### Why it matters on NVIDIA

- **[unverified]** NVIDIA's driver has not reliably provided implicit synchronisation
  of dmabufs. Before explicit sync, the common symptoms on Wayland were flicker,
  frames shown before the client finished rendering, and stutter. They showed in
  Firefox, Chromium (Ozone/Wayland), games through DXVK/VKD3D under Proton, and
  Xwayland.
- **[unverified]** From driver 555 on, NVIDIA's EGL (egl-wayland) and Vulkan WSI use
  `wp_linux_drm_syncobj_v1` when the compositor offers it. They signal an acquire
  timeline point when rendering is done and wait on a release point before reusing a
  buffer.
- Without the protocol, a client falls back to the old path. On the owner's machine
  that means the flicker class of bugs can appear in GPU clients under sash-wm on DRM.
  CLAUDE.md (M8) defers the decision to the first bare-metal run.
- Stage C has since happened: plan.md line 914 records the desktop on the hardware.
  No flicker report is recorded in plan.md. Whether GPU Firefox or a Vulkan game
  flickers on sash-wm DRM today has not been measured.

### Options

- (a) Do not build it. Clients keep their implicit path; whether NVIDIA clients
  flicker on sash-wm is left to chance.
- (b) Build the protocol, DRM only, behind the eventfd probe (recommended).
- (c) (b) plus Smithay's implicit `DmabufBlocker` for dmabufs that come without an
  acquire point (a later, separate step).

### What sash-wm does today [code]

- `zwp_linux_dmabuf_v1` v5 with default feedback only (dmabuf.rs; one tranche, the
  main device).
- No blockers of any kind:
  - No `add_blocker`, no `generate_blocker` and no `DmabufBlocker` in sash-wm.
  - A dmabuf commit applies at once and is sampled at the next frame.
  - On Mesa the GL driver's implicit sync covers this. On NVIDIA it depends on the
    driver.
- The DRM backend uses `DrmCompositor` with `FrameFlags::DEFAULT`
  (backend/drm/mod.rs:1008).

### What Smithay 0.7.0 gives [smithay]

- **The protocol: `wayland::drm_syncobj`**
  - Compiled with `backend_drm`, which sash-wm already enables.
  - `DrmSyncobjState::new(display, DrmDeviceFd)`, or `new_with_filter` for a
    per-client filter.
  - `supports_syncobj_eventfd(device)` is the probe; the module docs say to expose the
    global only when it returns true.
  - The commit hook enforces the protocol errors: an acquire point without a buffer,
    an acquire without a release, a release point not after the acquire point on the
    same timeline.
  - It signals the release point of a replaced pending state at once, and the current
    one when every reference to the `Buffer` is dropped.
- **The acquire wait is left to the compositor**
  - The module says: "the implementation here assumes acquire fences are already
    signalled when the surface transaction is ready. Use `DrmSyncPointBlocker`."
  - So sash-wm must do the following in a pre-commit hook:
    - read the pending acquire point;
    - call `DrmSyncPoint::generate_blocker()`, which gives a `Blocker` and a calloop
      `DrmSyncPointSource` (an eventfd from `drmSyncobjEventfd`);
    - add the blocker with `compositor::add_blocker`;
    - insert the source into calloop;
    - when it fires, call `CompositorClientState::blocker_cleared` for the client.
  - This is the same machinery as Smithay's implicit `DmabufBlocker`.
- **The DRM compositor**
  - When a Wayland buffer has an acquire point, `DrmCompositor` assumes it is already
    signalled (compositor/mod.rs:228, comment "Assume `DrmSyncobjBlocker` is used").
    For plane scan-out it passes a signalled fence.
  - For its own rendering it already uses `IN_FENCE_FD` where the plane has it
    (surface/atomic.rs:1259).
- **No other dependency.** Everything needed is already in the tree: drm-ffi syncobj
  ioctls and calloop. **No new crate.**
- **No per-client cap on timelines.** None was found in the module. sash-wm's limits
  practice (limits.rs) suggests one.

### What the DRM backend needs

1. **At startup.**
   - Open the import device as a `DrmDeviceFd`: the render node of the GPU that
     renders, or the primary device sash-wm already holds.
   - Run `supports_syncobj_eventfd`. If it passes, create the global; if it fails, log
     it and offer no global.
2. **A pre-commit hook per surface**, set up in `new_surface`.
   - The hook adds a blocker for any acquire point as above.
   - The calloop source for each point is removed when it fires, or when the surface
     or client goes away.
3. **A cap.**
   - At most N live timelines per client, and at most M pending blockers per surface
     (constants, proposed when built).
   - A client beyond a cap gets a protocol error. Same practice as the M13a limits.
4. **The global is DRM only.**
   - Nested (winit) has no `DrmDeviceFd`. Hyprland already syncs sash-wm's own frames
     (M8 note).
   - The nested backend could open a render node, but the host's implicit sync covers
     nested. Recommended: DRM only.
5. **The renderer rebuild (M11a) and VT switch.**
   - Timelines are kernel objects on the device fd. They survive a renderer rebuild
     (same device).
   - **[unverified]** On a pause, pending blockers should keep waiting and the commit
     apply after resume; not checked in the code or on hardware.
   - `update_device` exists for a device change. It is not needed with one GPU.
6. **Release-point retention (Sash-specific risk).**
   - The release point is signalled only when every `Buffer` reference drops.
   - ghosts.rs keeps `GlesTexture` clones of closing windows, not `Buffer`s **[code]**.
     So the release can be signalled while a ghost still samples the texture, and the
     client may draw into that buffer again. For a closing window the client is usually
     gone, so the effect is a rare wrong last frame in the fade-out, not a stall.
   - The resize path "draw the last buffer at the new size" holds the current buffer,
     as before. That is correct: the buffer is still on screen.
   - Before building, check the switcher previews (switcher.rs) and the blur
     (blur.rs). The blur samples the output, not client buffers.

### The fallback (no kernel or driver support)

- If `supports_syncobj_eventfd` fails, no global is offered.
  - **[unverified]** `drmSyncobjEventfd` needs Linux 6.6 or later; trixie ships 6.12.
  - **[unverified]** Debian trixie's packaged NVIDIA driver may be in the 550 series,
    which predates 555.
- Clients then use their implicit path, as today. That is the trixie case unless the
  user installs a newer driver.
- Recommended in addition: a `DmabufBlocker` for dmabufs without an acquire point.
  - **[smithay]** `Dmabuf::generate_blocker` (backend/allocator/dmabuf.rs:286) and
    `DmabufBlocker` wait until the dmabuf's implicit fences are
    readable.
  - It removes a class of half-rendered frames on drivers that do attach implicit
    fences, at the cost of one poll source per pending commit.
  - It is a separate, small step. Its effect on NVIDIA is unverified.

### Risks

- **A client that never signals its acquire point.**
  - Its commits wait forever. The window keeps its old content and nothing else is
    blocked: blockers are per surface.
  - **[smithay]** Each commit becomes its own transaction in the client's queue
    (wayland/compositor/tree.rs and transaction.rs), and a blocked transaction keeps
    its cached state and buffer. A client that keeps committing behind an unsignalled
    point grows that queue without bound. The per-surface cap on pending blockers
    (item 3 above) is therefore required, not optional: beyond it the client gets a
    protocol error.
  - The System monitor's "Not responding" ping is unrelated and unchanged.
- **Release points and plane scan-out.**
  - With direct scan-out (section 2.2), the release is signalled only when the flip
    that replaced the buffer completes. That is correct, but untested here.
- **Recorder and logs.** Timelines are fds and points are numbers. Nothing user-visible
  is recorded. Recorder events would be `syncobj_global` (on/off) and protocol-error
  counts, with no ids.
- **The originality rule.** Anvil and niri contain this exact wiring (pre-commit hook,
  blocker, calloop source). Write it from the description above, without the examples
  open.

### Does it need the hardware run?

- **Yes, to verify; no, to build.**
  - The protocol errors, the blocker ordering (a commit does not apply until its point
    is signalled) and the caps can be tested in the headless harness with a stand-in
    for the point, a test-only trait over "signalled yet?".
  - Real timelines need a DRM device with `DRIVER_SYNCOBJ_TIMELINE`. That is a GPU
    test, ignored without a GPU like the existing GPU tests. It opens a render node
    (never the display). Whether the owner allows tests to open a render node is a
    question for the owner.
- What only the hardware can show is the before and after on NVIDIA:
  - GPU Firefox (through `start_firefox`) on an animated local page;
  - a Vulkan test (vkcube);
  - a Proton game, run by the owner;
  - the flicker, and frame-interval histograms with and without the global.
- **Debug only:** `SASH_DEBUG_NO_SYNCOBJ=1` hides the global so the same build can be
  compared. It must be absent from release builds, like the other `SASH_DEBUG_*`
  switches.

### Recommendation

- Build it first, DRM only, with caps and the `SASH_DEBUG_NO_SYNCOBJ` comparison
  switch.
- Then the owner runs the before and after on the hardware.
- The implicit `DmabufBlocker` is a separate small step after that.

### Tests

- Headless:
  - Each protocol error disconnects only that client.
  - A blocked commit does not apply until the stand-in signals.
  - A destroyed surface or client with a pending blocker leaves no calloop source
    behind.
  - Caps.
  - No global when the probe fails.
  - No global nested.
- GPU, ignored without a GPU:
  - A real timeline: signal from the test; the commit applies.
  - The release point is signalled after the buffer is replaced and drawn.
- Leak test: nothing from timelines reaches the recorder.
- Hardware, the owner: the comparison above.

**Size: small to medium**, about 300 to 500 lines with the tests. No new crate.

---

## 2. Games

### 2.1 Tearing (wp_tearing_control_v1 and async page flips)

**Options.**

- (a) Do nothing. VRR, under way elsewhere, gives most of the latency benefit without
  tearing.
- (b) Accept the protocol's hint and use it later.
- (c) Full tearing: an async flip for a fullscreen window that asks for it and is on
  the primary plane.

**What Smithay 0.7.0 gives [smithay]: nothing usable.**

- No `wayland::tearing_control` module. The protocol XML is in wayland-protocols
  0.32.13 (staging, already compiled through Smithay), so sash-wm could serve the
  global itself. It is one hint per surface: `vsync` or `async`.
- No async flip path:
  - `AtomicDrmSurface` always commits with `PAGE_FLIP_EVENT | NONBLOCK`
    (surface/atomic.rs:888).
  - `DrmSurface::page_flip(planes, event)` takes no flags.
  - `DrmCompositor::queue_frame(user_data)` takes no flags.
  - drm 0.14.1 has `AtomicCommitFlags::PAGE_FLIP_ASYNC` and
    `DriverCapability::AtomicASyncPageFlip`, but Smithay never passes the flag.
  - Reaching it would mean bypassing `DrmCompositor` for the fullscreen case: sash-wm
    builds its own atomic request with the client's framebuffer. Or it would mean a
    patched Smithay, which CLAUDE.md rules out ("stay on the 0.7.0 release").
- **[unverified]** The kernel accepts atomic async flips from 6.8, only when nothing
  but the primary plane's `FB_ID` changes. Driver support varies. Whether the NVIDIA
  open module 620 reports `DRM_CAP_ATOMIC_ASYNC_PAGE_FLIP` is unknown. A read-only
  probe (extending tools/drm-probe.py) would answer it; the owner runs it.

**Risks.**

- Full tearing needs direct scan-out (2.2) first, because the client buffer must be
  the primary plane's framebuffer.
- It needs a second commit path beside `DrmCompositor`, with its own error, recovery
  and VT handling.
- The cursor plane must not change in the same commit.
- Pacing, the flip watchdog and presentation-time must understand flips that are not
  at vblank.
- Highest risk of the items here.

**Recommendation.** Option (a) for now.

- Do not serve the tearing global until async flips exist. A protocol that is accepted
  but ignored is a dead control.
- Record "blocked by Smithay 0.7.0".
- Revisit when Smithay is updated, or if the owner wants the bypass after VRR and
  direct scan-out are in.

**Tests (if built later):** the hint per surface, honoured only for a fullscreen,
directly scanned-out window; the GPU-only path; the hardware run.

**Size: large** (the bypass), or **small** for the protocol alone, which is not
recommended.

### 2.2 Direct scan-out of fullscreen windows

**Today [code], a contradiction to fix in docs/plan.md:**

- plan.md line 302 says a fullscreen window "keeps its buffer and can still be scanned
  out directly".
- In fact backend/drm/mod.rs:387 builds `GbmFramebufferExporter::new(gbm, None)`, and
  Smithay documents `None` as "direct-scanout of client-buffers won't be used"
  **[smithay]**. The comment above it says so too ("No direct scan-out of client
  buffers yet: everything is composited").
- **Nothing is scanned out today but the cursor.**
- `MaskedSurface::underlying_storage` (rounded.rs:363) does pass the buffer through
  when the window has no mask. Fullscreen windows are square, so the element side is
  ready.
- dmabuf feedback has one tranche: the main device, with no scan-out tranche. Clients
  are not told which formats and modifiers the primary plane can show.
- All elements use `Kind::Unspecified` or `Kind::Cursor`. Smithay 0.7.0's `Kind` has
  only these two, so there is no "scan-out candidate" marking to add **[smithay]**.

**What enabling it takes.**

1. Pass the render node to `GbmFramebufferExporter::new(gbm, Some(node))`. This is a
   one-line change, but it is the whole feature.
2. Use `FrameFlags::ALLOW_PRIMARY_PLANE_SCANOUT_ANY` as well as `DEFAULT`. Without it,
   only buffers in the swapchain's format (XRGB/ARGB8888) qualify. Games often use
   10-bit or other formats.
3. Add a scan-out tranche to the dmabuf feedback while a window is fullscreen:
   `DmabufFeedbackBuilder::add_preference_tranche` (**[smithay]**
   wayland/dmabuf/mod.rs:341) with the primary plane's formats,
   sent per surface. Without it, NVIDIA clients may pick modifiers the plane cannot
   show, and nothing changes.
4. Nothing may be drawn above the fullscreen window, or the frame falls back to
   composition (correct, but slower). That includes:
   - the overlay layer (banners, the volume OSD);
   - the drag icon;
   - client cursors are fine: they go on the cursor plane.
   - Night light is a gamma LUT on the CRTC and costs nothing. The dim is never on a
     fullscreen window. Blur is first-party only.

**Risks.**

- **[unverified]** NVIDIA with GBM scan-out of client buffers: other Smithay
  compositors do it, but it has had driver bugs. Needs the hardware.
- Release timing with explicit sync (section 1): the buffer stays in use until the
  next flip.
- Wrong colours if a format is accepted that the plane shows differently. The TEST_ONLY
  commit Smithay does per candidate guards against refusals, not against colour.
- The M11a renderer-recovery paths must still hold when the primary plane holds a
  client framebuffer. The rebuild resets the compositor's buffers.

**Benefit.**

- A 5120x1440 XRGB frame is 29.5 MB. At 240 Hz, composition copies about 7 GB/s
  through the GPU for a fullscreen game.
- Scan-out removes that copy and one GPU pass of latency.
- sash-wm's own frame cost is already small: **[measured]** p50 0.46 ms, p99 1.1 ms at
  5120x1440@240, in a debug build (plan.md line 914). The gain is GPU bandwidth and latency, not
  sash-wm CPU time.

**Recommendation.**

- Build it after explicit sync. Steps 1 and 2, with a debug-only switch to turn it off.
- Then the scan-out tranche (step 3).
- The recorder already reports "plane" versus "composited" for the cursor
  (backend/drm/mod.rs). Extend it to the primary plane, so the hardware run can show
  whether a fullscreen game is really scanned out.

**Tests.**

- Headless:
  - `underlying_storage` is `Some` for an unmasked fullscreen surface and `None` for
    masked ones (exists in part).
  - The feedback gets the tranche when a window goes fullscreen and loses it after.
- GPU, ignored without a GPU: a fullscreen dmabuf window and the frame's plane
  assignment.
- Hardware, the owner:
  - vkcube or a game, fullscreen: the recorder says primary-plane scan-out;
  - a banner arriving falls back to composition and back again;
  - frame-interval histograms.

**Size: small** for steps 1 and 2 (the code is small; the risk is the hardware), and
**small to medium** for the tranche.

### 2.3 Keyboard shortcuts inhibit (zwp_keyboard_shortcuts_inhibit_v1)

**Use.**

- VMs (virt-manager, GNOME Boxes), remote desktop (Remmina, FreeRDP) and some games
  want every key, Super and Alt+Tab included.
- Without it, sash-wm eats keybinds before the client: "Keys that trigger a keybind
  are not forwarded to clients".

**What Smithay 0.7.0 gives [smithay].**

- `KeyboardShortcutsInhibitState` and a `KeyboardShortcutsInhibitHandler`.
- `KeyboardShortcutsInhibitHandler::new_inhibitor` (keyboard_shortcuts_inhibit/mod.rs:234) is called with a `KeyboardShortcutsInhibitor`. The compositor
  decides and calls `activate()` or `inactivate()`. `is_active()` is read when keys
  arrive.
- The policy is entirely the compositor's. sash-wm has none today **[code]**.

**The trust angle: keys that must always stay with Sash.**

- The baseline is today's `Action::is_global` **[code, keybinds.rs:110]**:
  - Quit;
  - ToggleLauncher;
  - StartShell;
  - Lock;
  - Media keys;
  - StartSystemMonitor;
  - plus the VT switch and the debug hotkey, which are handled before the table.
- Proposed: always kept, whatever an inhibitor says:
  - **the VT switch** (logind-level; the escape of last resort);
  - **Quit** (mod+Shift+E);
  - **Lock** (mod+L). A VM must not be able to stop the user locking the screen;
  - **StartShell** and the recovery terminal (recovery);
  - **StartSystemMonitor** (an app that froze while holding the keyboard);
  - **a new "give shortcuts back" chord** that deactivates the inhibitor until the
    surface asks again. **[unverified]** GNOME uses Super+Escape for this; the chord is to be proposed
    and checked for clashes. It is a new keybind action, so it needs the owner.
- Passed to the client while active: every other chord, Alt+Tab and ToggleLauncher
  included.
- Media keys: proposed to stay with Sash. They touch no window, and a VM rarely wants
  them. **Owner's choice.**
- The `SpawnTerminal` recovery action is not global today **[code]**. Whether it
  should be kept under an inhibitor is part of the same question.
- Pointer rows: mod+drag and mod+right-drag. The protocol is about keyboard shortcuts
  only. Proposed: pointer bindings stay with Sash. A VM sees the modifier press but
  not the drag.
- Session lock: while locked, the session gets no input at all (L1). An inhibitor is
  inactive while locked and comes back after unlock only if its surface has focus
  again.
- The protocol says an inhibitor applies only while its surface has keyboard focus.
  Focus moving away deactivates it.

**Ask the user, or not?**

- Options:
  - (a) Grant to any focused client that asks.
  - (b) Grant, and show a notice each time it becomes active: "Shortcuts go to
    <app>. <chord> gives them back." The notice is informational, not a
    confirmation.
  - (c) Ask once per app with Allow / Don't allow, remembered.
  - (d) Only for fullscreen windows.
- (c) needs a stored per-app permission list (a new entry on the closed settings list)
  and is a confirmation for a non-destructive action, which the UX rules discourage.
- (d) breaks windowed VMs.
- **Recommendation: (b)**, with the escape chord and the fixed list above. The notice
  is a shell banner through sash_shell_v1 (a new event: needs the owner). The app name
  in it is client text.

**Risks.**

- A malicious client grabs every chord. This is mitigated by the fixed list, the
  escape chord, focus-only scope and the visible notice.
- Interaction with the M19a typing guard and focus-follows-cursor: an inhibitor follows
  keyboard focus, so sloppy focus moving away ends it. That is expected, but is to be
  documented.

**Tests.**

- Headless:
  - Each kept chord still acts with an active inhibitor.
  - Every other chord reaches the client.
  - The escape chord deactivates it.
  - A focus change deactivates it.
  - Lock deactivates it.
  - A destroyed surface removes it.
  - The notice event is sent once per activation.
- The keybind table's collision test covers the new chord.

**Size: small to medium.** Needs from the owner: the kept list, the escape chord, the
notice event.

### 2.4 The cost of a fullscreen game under Sash's per-frame work

- **[code]** Each frame, `render::output_elements` builds elements for every visible
  window, layer and overlay. Windows under a fullscreen window are not skipped when
  building the list.
  - Smithay's damage tracker culls what an opaque element covers, but only if the
    fullscreen surface is opaque: an XRGB buffer, or an opaque region set.
  - Games are usually XRGB, but this is unmeasured.
- **[code]** Costs that stay at zero or near it:
  - night light (CRTC gamma);
  - the dim (never on fullscreen);
  - rounding (fullscreen is square);
  - blur (first-party glass only; covered glass may still be computed: **unmeasured**,
    to check in blur.rs's damage handling);
  - the cursor on its plane.
- **[measured]** sash-wm frame p50 0.46 ms and p99 1.1 ms at 5120x1440@240 (the
  desktop, a debug build, plan.md line 914). That is sash-wm's CPU time; the GPU time
  of composition is not measured and is what direct scan-out removes (see 2.2).
- Proposed measurement (no fix in advance): on the hardware, a fullscreen vkcube and a
  game, with explicit sync on, and scan-out off then on. Record:
  - render time p50/p95/p99;
  - the frame-interval histogram;
  - whether windows under the fullscreen one add draw time. Fix with an early cut of
    the element list only if they do.
- **Size: small** (a measurement script entry and, if needed, the cut).

---

## 3. Input

### 3.1 Settings: the input group

**A contradiction to report** (CLAUDE.md is not edited here):

- CLAUDE.md, "Settings and configuration", says the input group "joins the closed
  settings list when the settings protocol is built; no input setting exists before
  then".
- The settings protocol exists, and the input group is already built **[code]**:
  - sash-wm/src/settings.rs keys: `keyboard.layout`, `keyboard.variant`,
    `keyboard.repeat_delay`, `keyboard.repeat_rate`, `cursor.size` (24, 36, 48),
    `pointer.speed`, `pointer.natural_scrolling`, `pointer.tap_to_click`.
  - Applied by sash-wm. The keymap goes through `set_xkb_config`, and repeat through
    `change_repeat_info`.
  - On DRM, libinput devices get speed, natural scrolling and tap through
    backend/drm/input.rs, at plug-in and on change.
  - Settings has a "Keyboard and mouse" page: a layout search, repeat pickers, speed,
    natural scrolling, tap-to-click, cursor size and the shortcut list.
- The owner should confirm the rule text is out of date.

**Gaps found [code].**

- **More than one layout and switching between them.**
  - The validator accepts `us,dk`, but Settings' picker sets one layout code
    (`Target::Set("keyboard.layout", code)`).
  - There is no `keyboard.options` key, so no `grp:` toggle.
  - There is no keybind action to switch.
  - `apply_keymap` passes layout and variant only. Smithay builds its xkb context with
    `CONTEXT_NO_FLAGS`, so an unset `options` falls back to `XKB_DEFAULT_OPTIONS` from
    the environment **[smithay]**.
  - So a second layout is not reachable from Settings. It is reachable only by
    starting sash-wm with `XKB_DEFAULT_OPTIONS=grp:...` in the environment and a
    `us,dk` value already stored (not tested).
- **What switching needs.**
  - Settings: an ordered list of a few layouts instead of one (**[unverified]** xkb
    allows at most 4 groups).
  - A keybind action "next layout": Super+Space is common; the chord is to be
    proposed. **[smithay]** `KeyboardHandle::with_xkb_state` gives an `XkbContext`
    with `set_layout(Layout)` and `cycle_next_layout()` (input/keyboard/mod.rs:495,
    516), which update the group and send it to clients in `modifiers`.
  - An indicator: the dock's right zone or quick settings, and the lock screen.
- **The lock screen's layout indicator** (sash-shell/src/shell/lock.rs, line 715)
  reads `XKB_DEFAULT_LAYOUT` only. It ignores the `keyboard.layout` setting, so it can
  show the wrong layout.
- **The greeter** (inferred, not traced in code: sash-wm --greeter writes no state,
  state.rs:210 adds the keyboard with `XkbConfig::default()`, and no greeter-specific
  keymap code was found) most likely uses the environment's keymap. A user whose session layout differs types their password in the greeter's
  layout. A real risk for non-US users, to fix with switching.
- **Pointer acceleration profile** (flat versus adaptive). Missing; wanted by gamers
  ("raw" mouse input). libinput's `config_accel_set_profile` exists in the input crate 0.9.1 (device.rs:612)
  already in the tree. It would be a new key `pointer.accel_profile` (adaptive, flat),
  a new list entry for the owner.
- **One speed for mice and touchpads.** Separate speeds would be another new key.
  Proposed: not now.
- **Scroll speed and button mapping (left-handed).** Missing. Proposed: not now
  (left-handed could join the input group if asked).

**Recommendation.**

1. Layout switching: the layout list in Settings, a "next layout" switch
   keybind (no `grp:` option needed), the indicator, the lock screen reading the
   setting, and the greeter offering the chosen user's layouts. That needs a small greeter-readable copy like
   the lock picture.
2. `pointer.accel_profile`, if the owner adds it to the list.

**Tests.**

- The keymap with two layouts compiles.
- The switch keybind cycles groups and clients get the group in `modifiers`.
- The indicator follows.
- The lock screen shows the setting's layout.
- A device added gets the profile (the fake device in input.rs).
- Golden of the Settings rows.

**Size: medium** for switching across sash-wm, Settings, the shell and the greeter;
**small** for the profile.

### 3.2 Touchpad gestures

**Today [code].** sash-wm/src/seat.rs:606 receives `GestureSwipe*`, `GesturePinch*` and
`GestureHold*` from libinput and only resets the idle clock. Clients get nothing, and
nothing in Sash acts on them.

**What Smithay 0.7.0 gives [smithay].**

- libinput gesture events through `InputEvent`.
- `wayland::pointer_gestures` (`PointerGesturesState`, zwp_pointer_gestures_v1). The
  pointer handle forwards swipe, pinch and hold to the focused client: pinch-zoom in
  Firefox, Gallery and maps.

**Options.**

- (a) Forward everything to clients. Small and safe.
- (b) Sash keeps 3- or 4-finger swipes for itself: horizontal for the next and
  previous workspace, which needs the workspaces under way; vertical up for the window
  switcher or an overview, which is not designed. Everything else is forwarded.
- (c) Also a 1:1 "follow the fingers" workspace slide.
  - That touches the animation rules: pointer-driven changes are never animated, and
    the release animates from where it was.
  - A finger-following slide is the same pattern as a drag, but it is a new design
    (docs/design.md has no gesture values).

**Risks.**

- Finger counts clash with apps. GNOME keeps 3 fingers, KDE 4. Proposed: 4 fingers for
  Sash and 3 for apps? **Owner's choice.**
- "Every mouse action has a keybind": the workspace keybinds cover it.
- A gesture value or threshold needs docs/design.md entries (the owner's rule on
  design values).
- The owner's machine is a desktop. Touchpads can be tested only with synthetic
  events, and by whoever has a laptop.

**Recommendation.** (a) now: forward pinch, swipe and hold to clients. Then (b) for
workspaces once they exist, with fixed constants (no setting). Leave (c) until the
owner designs it.

**Tests.** Headless with synthetic libinput-style events through the same handlers:

- Pinch reaches the focused client through zwp_pointer_gestures_v1.
- A swipe with Sash's finger count switches the workspace and reaches no client.
- A swipe with the other count reaches the client.
- Idle still resets.

**Size: small** for (a), **small to medium** for (b).

### 3.3 Laptop basics

The owner's machine is a desktop, so none of these can be verified on it.

| Item | What exists [code] | Gap and proposal |
|---|---|---|
| Lid switch | sash-wm handles no `SwitchToggle`. logind's default `HandleLidSwitch=suspend` runs, and sash-shell holds a logind **delay inhibitor** for sleep and locks on `PrepareForSleep(true)` (sash-shell/src/system/session.rs). So lid close probably locks, then suspends. Read from code, not tested. | Docked (an external monitor, lid closed): logind's default (**[unverified]** `HandleLidSwitchDocked=ignore`) keeps it awake, but sash-wm drives one connector only (M9), so the internal panel stays the output. That waits for the multi-monitor work. No code now. |
| Battery | None. display-manager-investigation.md part 2 left out UPower. | UPower over the system bus (zbus, which is in the tree): read only. Level, charging and time left in the dock's right zone and on the Power page; a low-battery notification. No polkit. Text from UPower (device models) is client text. **Small to medium.** |
| Power profiles | None. | power-profiles-daemon over D-Bus (**[unverified]** packaged in trixie; its D-Bus name changed to `org.freedesktop.UPower.PowerProfiles`, with the old name kept). Three choices in quick settings and on the Power page. **[unverified]** Polkit allows the active local session by default. Not a Sash setting (the daemon owns it), so no new list entry. **Small.** |
| Brightness keys | Built: `XF86MonBrightnessUp/Down` are global media keys (keybinds.rs) sent to the shell, which sets brightness through logind `Session.SetBrightness` from `/sys/class/backlight` (sash-shell/src/system/brightness.rs), with the OSD. Keyboard backlight (`XF86KbdBrightness*`) is not handled. | Keyboard backlight through the same logind call (**[unverified]** that `SetBrightness` accepts the `leds` subsystem). **Small.** |
| Dimming, battery timers | Left out on purpose (display-manager-investigation.md). | Unchanged unless asked. |

- **What Smithay 0.7.0 gives [smithay]:** the libinput backend turns switch events
  into `InputEvent::SwitchToggle` (`backend::Switch::Lid` or `TabletMode`), which
  sash-wm ignores today. Nothing else here is Smithay's: UPower, power profiles and
  logind are D-Bus, through sash-shell's zbus thread.
- **Risks:** handling the lid in sash-wm as well as logind would double-suspend or
  fight logind; proposed: sash-wm keeps ignoring the switch (logind owns it) until the
  multi-monitor work needs "lid closed, external screen on". D-Bus text (battery
  model names) is client text. Tests must never reach the owner's system bus.
- **Tests:** a stand-in UPower and power-profiles service on a private bus (as the
  MPRIS and notification tests do): level, charging, a low-battery notification,
  profile switching, the service missing (rows hidden, not "unavailable" forever).
  The lid path: the existing session.rs inhibitor tests cover lock before sleep.

### 3.4 Input methods and on-screen keyboards (short)

**What exists.**

- **[smithay]** Smithay 0.7.0 has `input_method` (zwp_input_method_v2, with popups and
  a keyboard grab), `text_input` (zwp_text_input_v3) and `virtual_keyboard`
  (zwp_virtual_keyboard_v1).
- **[code]** sash-wm offers none of them. sash-ui has no text-input-v3 client side.
  CLAUDE.md: no IME in v1, decided together with the IME trust question. Input method
  and virtual keyboard are on the privileged list (M13a), so only programs sash-wm
  starts from the fixed root-owned list could bind them.

**Engines on trixie [unverified].**

- fcitx5 (5.1.x) speaks zwp_input_method_v2 and the virtual keyboard: the
  wlroots-style path Smithay supports.
- ibus (1.5.x) on Wayland speaks only zwp_input_method_v1, which Smithay does not
  have. ibus works only through GTK and Qt IM modules over D-Bus, which bypass the
  compositor.
- squeekboard (an on-screen keyboard) uses input-method-v2 and the virtual keyboard.

**The trust question (still open).** Making fcitx5 or squeekboard privileged means
adding a third-party program to the fixed spawn list: it sees every key typed into
text fields, passwords included. Text-input-v3's content-purpose lets an IME skip
password fields, but that is the IME's choice.

- Options: (a) none, as now; (b) fcitx5 only, started by sash-wm from
  `/usr/bin/fcitx5` when the user turns it on; (c) any IME the user names (refused:
  it breaks the fixed-list rule).

**Recommendation.** Keep the known limit. If the owner wants CJK input, (b) is the
smallest step:

- text-input-v3 and input-method-v2 in sash-wm, the method privileged;
- text-input-v3 in sash-ui's text field;
- a new list entry (an input-method on/off), which needs the owner.

On-screen keyboards later, the same way.

**Size: large** (sash-wm, sash-ui and the trust decision).

---

## Recommended order

1. **Explicit sync (DRM)**, with caps and `SASH_DEBUG_NO_SYNCOBJ`. Then the owner's
   before and after on NVIDIA.
2. **Direct scan-out of fullscreen windows**, steps 1 and 2, with recorder plane
   reporting. Then the dmabuf scan-out tranche. The owner's hardware run with a game.
3. **Fullscreen cost measurement** (2.4), on the same run.
4. **Keyboard layout switching** (the layout list, switch keybind, indicator, lock
   screen and greeter fix).
5. **Keyboard shortcuts inhibit**, with the kept list, escape chord and notice.
6. **Gestures forwarded to clients** (zwp_pointer_gestures_v1); Sash's swipes when
   workspaces land.
7. **Laptop:** UPower battery, power profiles, keyboard backlight.
8. **`pointer.accel_profile`**, if added to the list.
9. **Implicit `DmabufBlocker`** for non-syncobj dmabufs.
10. **Later or blocked:** tearing (blocked by Smithay 0.7.0's flip API); IME and
    on-screen keyboards (the trust decision).

## Summary table

| Item | Size | Risk | Needs from the owner |
|---|---|---|---|
| Explicit sync (wp_linux_drm_syncobj_v1), DRM only | S–M | Medium: driver-specific, verified only on hardware; release timing vs ghosts | Approval to build (CLAUDE.md M8 rule); the hardware before and after run; whether GPU tests may open a render node; `SASH_DEBUG_NO_SYNCOBJ` |
| Implicit DmabufBlocker | S | Low | Approval |
| Direct scan-out (exporter node, primary plane any format) | S | Medium: NVIDIA scan-out bugs, colour formats; hardware only | Approval; hardware run with a fullscreen game; correcting plan.md line 302 |
| dmabuf scan-out tranche | S–M | Low–medium | Approval |
| Fullscreen cost measurement | S | Low | The owner runs it |
| Tearing control and async flips | L | High: bypasses DrmCompositor; not reachable through Smithay 0.7.0 | Whether to bypass at all; a read-only probe of `DRM_CAP_ATOMIC_ASYNC_PAGE_FLIP` run by the owner |
| Keyboard shortcuts inhibit | S–M | Medium (trust) | A new public global; the kept-key list; a new escape chord (keybind action); a new sash_shell_v1 notice event; media keys and recovery terminal kept or passed |
| Layout switching, indicator, lock and greeter fix | M | Low–medium (greeter state) | A new "next layout" keybind action and chord; how `keyboard.layout` holds a list in Settings; a greeter-readable layout copy |
| `pointer.accel_profile` | S | Low | A new key on the closed list |
| Gestures forwarded to clients | S | Low | Approval (a new public global) |
| Sash's own swipes (workspaces) | S–M | Low–medium | Finger count; design values in docs/design.md |
| UPower battery | S–M | Low | Approval; UI placement (dock or Power page) |
| Power profiles | S | Low | Approval |
| Keyboard backlight keys | S | Low | Approval (new media key rows) |
| IME (fcitx5, input-method-v2, text-input-v3) | L | High (trust: sees passwords) | The open IME trust decision; a new list entry; adding /usr/bin/fcitx5 to the fixed list |
| CLAUDE.md input-group wording | none | none | Confirm the rule text is out of date (the input group is built) |

## New crates

None, checked in Cargo.lock: drm 0.14.1, drm-ffi 0.9.1, input 0.9.1, calloop 0.14.5,
wayland-protocols 0.32.13 and zbus 5.19.0 are all there. sash-wm would reach drm,
input and wayland-protocols' server side through `smithay::reexports`, so no new
direct dependency of sash-wm either (if a direct `drm` dependency turns out to be
needed for the async-flip probe or bypass, it is listed for approval then, as xcursor
was). Everything above uses crates already in Cargo.lock through Smithay's enabled
features: drm and drm-ffi (syncobj and the atomic async flag), wayland-protocols with
`staging` (tearing-control), input (libinput's accel profile and gestures) and calloop,
plus zbus (UPower and power profiles), already approved for sash-shell and
sash-settings.
