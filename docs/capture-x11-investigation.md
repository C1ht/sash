<!-- SPDX-License-Identifier: Apache-2.0 -->

# X11 apps, screenshots, screen recording and sharing: investigation (2026-12-16)

The owner asked what a daily desktop is still missing. These are the three biggest
gaps:
1. X11 apps (Xwayland).
2. Screenshots.
3. Screen recording and sharing.

For each gap this report covers:
- the options;
- what Smithay 0.7.0 gives;
- what Debian 13 trixie ships;
- the trust and privacy risks against Sash's rules;
- a recommendation in small steps;
- the tests;
- a rough size.

No code was written. Nothing ran on the real display and nothing used sudo.

How the facts were gathered:
- **Read in the tree:**
  - sash-wm/src (keybinds.rs, capture.rs, blur.rs, trust.rs, data_device/, seat.rs,
    backend/drm);
  - sash-shell/src/portal.rs and sash-shell/data/sash.portal and sash-portals.conf;
  - tools/check-release.sh, deny.toml and Cargo.lock;
  - docs/plan.md ("Open questions", "Screen sharing");
  - docs/privacy-updates-investigation.md.
- **Read from the cargo registry:** Smithay 0.7.0's source (src/xwayland,
  src/wayland/xwayland_shell.rs, Cargo.toml features) and pipewire 0.10.1.
- **Read from the web:**
  - packages.debian.org, trixie: xwayland, libpipewire-0.3-dev and xdg-desktop-portal;
  - sources.debian.org: xdg-desktop-portal-gtk 1.15.3-1, gtk.portal.in;
  - xwayland-satellite's README and Cargo.toml on GitHub;
  - pipewire-sys's manifest on docs.rs.
- **Host packages (Arch):** xorg-xwayland 24.1.15, pipewire 1.6.12 and
  xdg-desktop-portal 1.22.1 are installed; xwayland-satellite is not.
- What other compositors do is **recalled, not verified** against their sources. It is
  marked that way where it appears.

## Where Sash stands today

- **No X11 at all.** Smithay is built without the `xwayland` feature. sash-wm also offers
  none of these protocols:
  - wp_viewporter (rounded.rs: "sash-wm offers no viewporter");
  - pointer constraints;
  - relative pointer;
  - fractional scale;
  - keyboard-shortcuts-inhibit.

  The only hit for any of them in sash-wm/src is that one comment.
- **No screen capture in a release build.**
  - sash-wm/src/capture.rs is `#[cfg(debug_assertions)]` (main.rs:36). It is triggered
    by SIGUSR1 and writes to `$SASH_CAPTURE_DIR`.
  - tools/check-release.sh fails the release build if `SASH_CAPTURE_DIR`,
    `sash-wm-capture-` or `sash_wm::capture` is in the binary.
  - Offscreen rendering itself is already used in release: blur.rs renders a surface's
    background into an `Offscreen` texture every frame that needs glass. So reading the
    scene into a texture is a proven release path. What is debug-only is the trigger and
    writing a file.
  - `png 0.18` is already a normal dependency of sash-wm (Cargo.toml:23), not a debug
    one.
- **No capture protocol.** No wlr-screencopy and no ext-image-copy-capture.
  - "Screen capture" is on the privileged list in "Trust and spawning", but nothing
    implements it.
  - Smithay 0.7.0 has no server side for ext-image-copy-capture-v1 or ext-image-capture-
    source-v1 (no match in its src/).
  - wayland-protocols 0.32.13 (already in Cargo.lock) ships both XMLs under staging/.
    sash-wm already enables the `staging` feature, for the client side used by its
    tests.
- **The portal backend serves Settings only.**
  - sash.portal declares `Interfaces=org.freedesktop.impl.portal.Settings;`.
  - sash-portals.conf says `default=gtk`.
  - So "the shell partly backs the portals" means: light or dark and the accent. There is
    no Screenshot or ScreenCast code at all.
- **gtk gives Sash no capture backend.**
  - trixie's xdg-desktop-portal-gtk is 1.15.3-1 (packages.debian.org). Its
    gtk.portal.in declares FileChooser, Print, Notification, Inhibit, Access, Account,
    Email and DynamicLauncher. Build-time placeholders add AppChooser, Lockdown,
    Settings and Wallpaper; the exact list as Debian builds it was not verified.
  - It has no Screenshot and no ScreenCast. Those live in xdg-desktop-portal-gnome, -kde
    and -wlr.
  - So today the ScreenCast and Screenshot portals have **no backend at all** in a Sash
    session. Apps that ask get an error.
  - This matches docs/privacy-updates-investigation.md: "no client can capture the screen
    today".
- **The keys are free.**
  - No row in keybinds.rs uses `Print` or `Sys_Req` (checked against docs/keybinds.md,
    which is generated from the table).
  - `Mods` has no Shift-only or Alt-only-for-a-plain-key variant that fits Shift+Print.
    See section 2.

---

## 1. X11 apps (Xwayland)

### Options

| | A. Smithay's X11Wm in sash-wm | B. xwayland-satellite as a separate client | C. No X11 (today) |
|---|---|---|---|
| What runs | `/usr/bin/Xwayland -rootless`, started through Smithay's `XWayland::spawn`. sash-wm is the X11 window manager (x11rb) in its own process. | `xwayland-satellite` starts Xwayland and acts as its window manager. Its README: "rootless Xwayland integration to any Wayland compositor implementing xdg_wm_base and viewporter". It accepts `-listenfd`, so a compositor can start it on demand. It shows each X11 window as an ordinary `xdg_toplevel` on Sash. | nothing |
| In sash-wm | X11Wm, the XwmHandler (about 25 methods, read in xwm/mod.rs; about 9 required), xwayland_shell_v1, mapping X11 windows into the layout, decorations, focus and stacking. Clipboard bridging between X11 and Sash's own data device, which Smithay cannot do for us (see below). | wp_viewporter (required by satellite). Optionally pointer constraints and fractional scale. Nothing X11-specific: the windows are xdg windows. | - |
| Trust | X11 parsing (x11rb) inside the compositor. A buggy or hostile X server reply reaches sash-wm. Smithay's XWM copies X11 selection data in sash-wm's process. | All X11 code in a separate process. A crash loses X11 apps only. sash-wm sees only Wayland. Satellite is third-party code (MPL-2.0) holding every X11 app's input while an X11 window is focused. | none |
| Debian 13 | Xwayland 2:24.1.6-1 (trixie). | **Not packaged in Debian** (no suite; packages.debian.org search). It would have to be built and shipped with Sash, about 20 crates of its own (xcb, hecs, ab_glyph, tiny-skia 0.12, sctk 0.20...). Needs Xwayland >= 23.1, which trixie meets. | - |
| Licence | Smithay MIT; x11rb MIT/Apache-2.0; Xwayland MIT/X11 (X.Org licence). | xwayland-satellite MPL-2.0 (allowed in deny.toml, but a weak-copyleft file-level licence for a shipped binary). | - |
| Window rules | Sash has full X11 knowledge: `_NET_WM_WINDOW_TYPE`, `WM_TRANSIENT_FOR`, size hints, `_MOTIF_WM_HINTS`. | Satellite converts these to xdg terms: transients become parents, popups become xdg_popups or subsurfaces. Some detail is lost, as decided by satellite. | - |
| HiDPI | Smithay's `client_scale` (xwm/mod.rs) and `set_xsettings` (Xft/DPI) let X11 apps render at physical pixels. | Satellite is an XSETTINGS manager and picks the smallest monitor's DPI (its README). It needs wp_viewporter. | - |

Others (recalled, not verified):
- GNOME, KDE, Sway, Hyprland and cosmic run one shared Xwayland for all X11 apps, with the
  compositor as the XWM. GNOME and KDE start it on demand.
- niri uses xwayland-satellite (option B).
- KDE has a "Legacy X11 App Support" choice that lets X11 apps receive keys typed into
  Wayland windows: never, modifiers only, or all (recalled; its default not checked).
- Nobody common runs one Xwayland per app, except sandboxing tools and gamescope (one
  nested X server per game).

### What Smithay 0.7.0 gives (read in its source)

- **The `xwayland` feature** adds encoding_rs and scopeguard (both new to Cargo.lock),
  plus x11rb's composite, xfixes and randr extensions. x11rb and x11rb-protocol are
  already in Cargo.lock.
- **`XWayland::spawn` looks Xwayland up in PATH** (xserver.rs). It runs
  `Command::new("Xwayland")`, clears the environment except PATH and XDG_RUNTIME_DIR, and
  takes extra `envs`.
  - That conflicts with "never looked up in PATH" (Trust and spawning).
  - Spawning Xwayland ourselves is not possible either. `X11Wm::start_wm` and
    xwayland_shell check `client.get_data::<XWaylandClientData>()` (start_wm unwraps it),
    and that type's fields are private, so only `XWayland::spawn` can make the client.
  - Workaround: pass `PATH=/usr/bin` in `envs`. On Unix, std's Command searches the
    child's PATH when it was changed. Before spawning, check that /usr/bin/Xwayland
    exists, is a regular file and is owned by root.
  - That is the rule's intent (a fixed root-owned path), but not its letter. **Owner
    decision.**
- **The Xwayland client's identity.** Xwayland's Wayland connection is a client with
  `XWaylandClientData`, not sash-wm's own client data. trust.rs must treat it as an
  ordinary client with one extra global, xwayland_shell_v1. Smithay's xwayland_shell
  filter already limits that global to the Xwayland client (xwayland_shell.rs:174).
  Every place in sash-wm that reads its own client data from a client must accept a
  client without it. Tested, not assumed.
- **X11Wm features:**
  - stacking (`raise_window`, `update_stacking_order_*`);
  - `set_cursor`;
  - XSETTINGS;
  - the RandR primary output;
  - selections: `new_selection` and `send_selection`. Smithay's own anvil bridges these
    through Smithay's `selection` module, which Sash does not use (sash-wm has its own
    data device).
- **Selection data passes through sash-wm**, read in xwm/mod.rs:
  - X11 to Wayland: `X11Wm::send_selection` sets the fd non-blocking and registers a
    calloop write source. `write_selection_callback` writes the X11 property data,
    INCR chunks included, into the fd inside sash-wm's process.
  - Wayland to X11: `XwmHandler::send_selection` hands sash-wm a pipe for the
    Wayland source. A calloop read source (`read_selection_callback`, rustix read)
    then reads the bytes back in sash-wm and writes them into an X11 property.
  - Both directions are non-blocking, but sash-wm holds the payload in memory.
  - The handler's `allow_selection_access` hook lets sash-wm refuse X clients' reads,
    for example while no X11 window has focus.
- **No lazy start in Smithay 0.7.** `XWayland::spawn` creates the X11 listening
  sockets (`prepare_x11_sockets`, pub(crate)) and starts the process at once. sash-wm
  cannot hold the socket and start Xwayland on the first connection. Smithay always
  passes `-terminate`, so Xwayland exits when its last X client disconnects (Xwayland's
  documented behaviour, not tested here). The display lock is then dropped and must be
  made again.
- **Xwayland's own needs.** sash-wm already serves xdg-output (output.rs). wp_viewporter
  (used by Xwayland for games that change resolution through RandR emulation, recalled,
  not verified) is missing. Without it such games run at the desktop resolution.

### Trust and privacy

- **X11 has no isolation between X clients.** Any X client can:
  - read every other X window's pixels;
  - read key events with XInput2 or XQueryKeymap polling while an X window has focus;
  - read the X selections at any time;
  - move and resize other X windows and inject events (XTEST).
- **What Xwayland limits by design.** It only receives Wayland input for its own
  surfaces, so:
  - keys typed into Wayland windows never reach X clients (as long as Sash never forwards
    them, the KDE option above);
  - Wayland windows' pixels are not in the X root window (rootless mode).

  So the exposure is X app against X app. This is a known, accepted cost everywhere.
- **Options to limit it:**
  - a. One shared Xwayland (everyone else). X apps can spy on X apps, not on Wayland
    apps.
  - b. One Xwayland per app (gamescope-style). Strong isolation, but about one X server
    per X app (tens of MB each, not measured). Apps that use several processes (Steam
    plus its games, Wine) need to share, which defeats it. Not recommended for v1.
  - c. Xwayland with `-listenfd` only and no abstract socket (Smithay's
    `open_abstract_socket = false`). This shuts out other network namespaces and
    sandboxes that do not get the socket file. Recommended in any case.
  - d. Start Xwayland lazily, on the first X client. **Not possible with Smithay
    0.7's API** (above). What is possible: start it at login, and start it again on
    the next app launch from the shell after `-terminate` made it exit. Or start it
    at login and again at once whenever it exits (an idle Xwayland always present,
    memory to measure).
- **The clipboard against the M10 rules.** Only the focused client may read. A
  Wayland→X11 bridge offers the selection to Xwayland as one client.
  - Rule proposed: the Sash selection is offered to Xwayland **only while an X11 window
    has keyboard focus**, as for any client.
  - Then every X client can read it, not only the focused one. That is inherent to X11
    and must be stated as a known limit.
  - X11→Wayland: an X selection becomes a Sash selection only when it is set while an X11
    window has keyboard focus (the "only the focused client sets it" rule).
  - With option A the bytes pass through sash-wm (above). That breaks "sash-wm never
    reads, writes or waits on a payload". It needs either an owner exception, done
    non-blocking on calloop with the same limits, or Sash's own bridge done outside
    sash-wm.
  - With option B satellite does the bridging in its own process, and sash-wm still
    never touches a payload.
- **No primary selection** stays as decided (M10). X11's PRIMARY is not bridged.
- **Focus and launches.**
  - X11 apps have no xdg-activation. Smithay maps `_NET_STARTUP_ID` only if we do.
  - `_NET_WM_PID` is set by the client itself, so the "process descends from the focused
    window's process" rule (owner, 2026-12-14) **cannot be trusted for X11 windows**.
  - Proposal: an X11 window maps focused only if an X11 window or Sash's launch of the
    app was the last user action, within the typing guard. Otherwise it maps unfocused
    with needs-attention.
- **DISPLAY for launched apps.** The dock and launcher start apps with a clean
  environment, so they must be told `DISPLAY=:N`.
  - With option A sash-wm knows N and must send it to the shell: a new sash_shell_v1
    event (a version bump).
  - With option B sash-wm starts satellite, which picks the display. It has to be passed
    the same way, or a fixed `:0` style choice made.
- **Titles and class names** (`WM_NAME`, `_NET_WM_NAME`, `WM_CLASS`) are client text:
  never logged or recorded, same as xdg titles.

### How X11 windows fit the window rules

| X11 window | Sash treats it as |
|---|---|
| a normal managed window | a toplevel: tiled or floating by the default mode, placed at the pointer (M19b) |
| `WM_TRANSIENT_FOR` set, or type DIALOG, UTILITY, SPLASH, TOOLBAR | forced floating, centred on the parent. Splash windows: the rule in plan.md that "comes with XWayland". |
| min size = max size in `WM_NORMAL_HINTS` | fixed-size: forced floating, never snapped |
| override-redirect (menus, tooltips, drop-downs) | drawn above its parent like a popup and never placed by the layout. Clicks outside do not dismiss it; X apps do that themselves. |
| `_MOTIF_WM_HINTS` without decorations (Steam, Electron, many games) | its own decorations: no bar, the hairline and rounding as for non-negotiating clients |
| others | the server-side bar, title from `_NET_WM_NAME` |
| `_NET_WM_STATE_FULLSCREEN` or a window covering the whole output (old games) | fullscreen by the M5 rules: one per monitor, above all |

Games also need pointer constraints and relative pointer, for Xwayland and native
Wayland alike. Without them mouse-look in most 3D games does not work. They are listed as
their own steps.

### HiDPI

- Sash has integer scale only today and no fractional scale.
- At scale 1 nothing special is needed.
- At scale 2:
  - Option A: Smithay's `client_scale` plus XSETTINGS `Xft/DPI` lets GTK and Qt X11 apps
    draw sharp at 2x. Apps that ignore XSETTINGS draw small.
  - Option B: satellite does the same as an XSETTINGS manager.
- Either way, mixed-DPI X11 is a known limit (one X screen, one DPI).

### Recommendation

**Option A, Smithay's X11Wm, one shared Xwayland started at login** (lazy start is not
possible with Smithay 0.7; restarted when it exits), with:
- the PATH workaround and the root-owned check;
- no abstract socket;
- the clipboard bridged only while an X11 window is focused.

Why A rather than B:
- satellite is not in Debian and would have to be vendored or packaged by Sash;
- it is MPL-2.0 third-party code with every X11 app's input;
- it hides X11 window types from Sash's float rules;
- it also needs viewporter first.

B's real advantages are that sash-wm stays out of X11 and out of payloads. If the owner
weighs "sash-wm never touches a payload" above the rest, B is the fallback, after
viewporter.

The clipboard payload question is the one owner decision A forces:
- a. an exception: sash-wm moves X11 selection bytes, non-blocking, with the M10
  limits, never logged; or
- b. no X11↔Wayland clipboard in the first step (a known limit), decided later.

Steps, a report and a STOP after each:
- **X1. Xwayland and the X11 window manager.**
  - The `xwayland` feature.
  - Xwayland started at login and again whenever it exits.
  - Managed windows in the layout by the table above.
  - Override-redirect windows.
  - Focus, stacking and the bar, with titles as client text.
  - `DISPLAY` to the shell through sash_shell_v1 (a new version).
  - No clipboard.
- **X2. Clipboard bridge**, by the owner's answer above.
- **X3. HiDPI** (client_scale, XSETTINGS) at scale 2.
- **X4. Pointer constraints, relative pointer and wp_viewporter** (Smithay has all three), for games on
  Xwayland and native.

### Tests

- In the headless harness, with Xwayland run from /usr/bin in test builds only:
  - an `xterm`-free X test client written with x11rb (test-only, a dev-dependency)
    maps a window that tiles at the pointer;
  - a transient and a fixed-size window float centred;
  - an override-redirect menu draws above its parent;
  - a `_MOTIF_WM_HINTS` window gets no bar;
  - a title never reaches the recorder (the leak test extended).
- **Trust:**
  - the Xwayland client sees no privileged global;
  - a Wayland client binding xwayland_shell_v1 fails;
  - no abstract socket;
  - Xwayland exiting through `-terminate` is restarted, and `DISPLAY` stays valid.
- **Clipboard (X2):**
  - an X client cannot read a Wayland selection unless an X11 window is focused;
  - a marker in a copied payload never reaches a log or bundle;
  - the M10 limits hold for X sources.
- **Robustness:** Xwayland killed mid-session leaves sash-wm running and its windows
  gone; restarting it on the next X client works.
- **Similarity:** X11Wm is used as a library. The XwmHandler code is written from
  Sash's own rules, not from anvil's xwayland.rs (the similarity check covers it).
- The trixie container build, with the `xwayland` package added to the guest for the VM
  scenario when VM tests resume.

**Size (rough):**
- X1 is about 2 500 to 3 500 lines with tests, the largest piece of the three gaps.
- X2 is about 800.
- X3 is about 300.
- X4 is about 600.

---

## 2. Screenshots

### A built-in screenshot tool (in-process, no protocol)

**Capture in release, safely.**
- `capture::render_rgba` already does exactly what is needed: render the current scene
  into an offscreen ABGR8888 texture with a fresh damage tracker and read it back.
- The offscreen render runs in release today for blur (blur.rs uses `Offscreen` and
  `Bind`). The **readback** (`ExportMem::copy_framebuffer`, `map_texture`) does not:
  it is used only in capture.rs, so it has never run in a release build.
- The capture trigger is wired only in backend/winit.rs, so **it has never run on
  DRM**. The first DRM run is the owner's.
- The readback is synchronous: a 5120x1440 RGBA frame is 29.5 MB. Its time against the
  frame budget (4.17 ms at 240 Hz) must be measured, p50/p95/p99. One dropped frame per
  screenshot is acceptable, a stall is not. Otherwise read back asynchronously:
  `copy_framebuffer` returns a mapping that can be mapped on a later frame.
- The work is moving that function to a new release module (for example
  `sash-wm/src/screenshot.rs`). Then:
  - the debug trigger (SIGUSR1, `SASH_CAPTURE_DIR`, the file name) stays in capture.rs
    and stays compiled out;
  - tools/check-release.sh keeps proving those three markers absent;
  - the script needs a change: the release module must not be named `capture`. That is
    an owner ask, because it changes the release check.
- **What is drawn into a screenshot:**
  - the scene at the output's physical size (5120x1440 is 29.5 MB RGBA; read back once
    per press, not per frame);
  - no cursor (a constant, as in GNOME's default);
  - never the lock screen. Keybinds are off while locked, so Print cannot fire then.
- On DRM the GlesRenderer lives in backend/drm (`renderer: GlesRenderer`, mod.rs:137).
  The capture runs between frames on the same renderer, like blur, so nothing is
  committed to the screen.

**Keys** (checked against keybinds.rs and docs/keybinds.md: no clash):

| Chord | Action | Note |
|---|---|---|
| Print | the whole screen (the monitor under the pointer) | `Mods::None` today means "neither Alt nor Super" and is used only by plain clicks. A key row with it is new but allowed by the matcher. |
| Shift+Print | a region | **Needs a new `Mods::Shift` variant** (Shift without mod, Ctrl or Alt). `held()` folds plain Shift into `None` today. |
| Alt+Print | the focused window | Rows match the raw keysym, level 0 (`raw_latin_sym_or_raw_current_sym`), so Alt+Print matches `Print`, not `Sys_Req`. Verify on hardware, and add a `Sys_Req` alias row if it does not. **Nested, Alt is the keybind modifier**, so Alt+Print nested is mod+Print, which is free. The existing `Mods::Alt` variant ("Alt, no Ctrl or Super", added for Alt+Tab) fits. |

- Every action is new, so it needs the owner's approval ("No action is added without
  asking").
- While a layer surface with exclusive keyboard holds the keyboard (the launcher),
  window-targeting keybinds do nothing. Proposal: the three screenshot keys are global,
  like the VT switch and quit, so the launcher can be captured too. While locked, all
  three stay off.

**Region selection: who draws it.**
- a. **The shell** (recommended).
  - sash-wm captures the full monitor first (a frozen picture, so menus and tooltips
    stay as they were) and hands it to the shell as a memfd through sash_shell_v1.
  - The shell shows it on an overlay layer surface with exclusive keyboard and lets the
    user drag a rectangle. It works by keyboard too: arrows move, Shift+arrows resize,
    Enter takes, Esc cancels. That meets "every mouse action has a keybind".
  - UI code stays out of the compositor, and the design values come from sash-ui.
- b. sash-wm draws the rectangle. No new protocol, but UI and text inside the compositor,
  against the M16 split. Not recommended.

**The window shot** renders only that window's elements (its surface tree, bar, outline
and rounding) offscreen at its visible rectangle. So a window half covered by another is
captured whole.

**Saving, and who writes the file.** Two choices:
- a. **sash-wm hands the pixels to the shell** (recommended). One memfd, sealed, RGBA,
  through a privileged sash_shell_v1 event. The shell then:
  - encodes PNG (sash-ui already has png 0.18);
  - writes `~/Pictures/Screenshots/Screenshot from YYYY-MM-DD HH-MM-SS.png` (the XDG
    pictures dir, else ~/Pictures), created with mode 0600 set explicitly, written
    atomically;
  - shows the notification.

  sash-wm then still never opens a user file. Elsewhere it "never opens the file" (the
  wallpaper, lock presets, paths to Files and the editor).
- b. sash-wm writes the file itself. Simpler, but a new kind of thing for sash-wm to do,
  and it would need the D-Bus notification sent by the shell anyway.

**The clipboard, against the M10 rules.** Two rules collide:
- "sash-wm never reads, writes or waits on a payload";
- "only the client with keyboard focus can set the selection".

Options:
- a. **The shell becomes the selection source by a privileged request** (recommended).
  - A new sash_shell_v1 request: "set this wl_data_source as the selection" (image/png),
    allowed for the shell only, regardless of focus.
  - The shell serves the bytes through the normal pipe path. sash-wm still never touches
    a payload.
  - Rule changed: "only the focused client sets the selection" gains one exception, the
    shell's screenshot.
  - Known limit: once the shell restarts, the clipboard picture is gone (as for any
    source that closes).
- b. sash-wm is an internal source. It writes the PNG into the reader's pipe, non-blocking
  on calloop. Rule changed: "never writes a payload". Not recommended.
- c. No clipboard copy. Fewer rule changes, but the brief asks for it.

**The notification.** "Screenshot saved" with the picture as image-data (at most 89 x 89,
the existing cap) and an "Open" button.
- Open goes through the shell's default-app path (Gallery when it is the image default).
- The shell posts it locally, since it is the notification server (B4a), so nothing
  crosses D-Bus.
- The file name is the user's data: never logged.

### The Screenshot portal for apps

- `org.freedesktop.impl.portal.Screenshot` (Screenshot and PickColor) in the shell's
  existing portal backend:
  - sash.portal adds the interface;
  - sash-portals.conf gets `org.freedesktop.impl.portal.Screenshot=sash`.
- **Consent: who asks.** Read in xdg-desktop-portal 1.20.3's src/screenshot.c:
  - For a **non-interactive** request to a backend of version 2 or later, the
    **frontend** asks. It reads the permission store (table `screenshot`, id
    `screenshot`).
    - A stored "no" is refused at once (response 2).
    - Otherwise it calls the **Access** backend's AccessDialog: "Allow %s to Take
      Screenshots?" / "%s wants to be able to take screenshots at any time.", Deny and
      Allow. Unsandboxed apps get "Allow Applications to Take Screenshots?".
    - When nothing was stored, the answer **is stored**: an Allow is permanent, "at any
      time".
  - In a Sash session the Access backend is **gtk** today (sash-portals.conf's
    `default=gtk`). So the consent dialog would be a GTK window, not first-party. The
    same holds for Camera (docs/privacy-updates-investigation.md, line 105).
  - With `interactive` true, the backend shows its picker. That is Sash's own UI (the
    same picker as above).
- **Options for first-party consent:**
  - a. The shell also implements `org.freedesktop.impl.portal.Access`
    (AccessDialog). Every consent dialog of every portal, Camera included, is then
    drawn by the shell. The frontend's remembering stays. **Recommended:** one dialog
    design, and Settings > Privacy can list and revoke the stored `screenshot` entries
    (an app allowed "at any time" must be visible and revocable).
  - b. The Screenshot backend reports version 1, so the frontend skips its check, and
    the shell asks every time itself. Nothing is stored, but this relies on old-version
    behaviour of the frontend.
- The app's name comes from the frontend (Flatpak app id). Unsandboxed apps cannot be
  named reliably, and the frontend's own strings already say "Applications".
- **The file.** The backend writes the picture to a file in `$XDG_RUNTIME_DIR` (or
  ~/Pictures/Screenshots when the app asked) and returns a `file://` URI. The frontend
  passes it to the app through the document portal for sandboxed apps.
- **Remembering.** With option a, the frontend remembers each app's answer in the
  permission store. Settings > Privacy then gets a "Screenshots" list: apps allowed,
  each with Remove. That is a read and delete of the store, no new setting, and it sits
  with the Camera and Location rows of the privacy investigation.
- The shell gets the pixels the same way as the built-in tool: a privileged sash_shell_v1
  request "capture now" (monitor, window or region), answered with a memfd. It is sent
  only by the shell, only after the dialog was answered.

### Trust and privacy (screenshots)

- No capture protocol is exposed by the built-in tool. Only sash-wm renders, and only on
  a key press it received itself (the keys are never forwarded).
- The pixels leave sash-wm only to the shell's privileged connection, as a sealed memfd,
  never to another client. The capture request is shell-only (`trust::shell_only`, as
  the window list is).
- The portal path adds a consent step for apps. Its risk is the remembered "Allow ...
  at any time", which must be listed and revocable in Settings > Privacy.
- Pictures and file names are the user's data: never logged, recorded or in a bundle.
  The debug recorder records only "a screenshot was taken" (no rectangle, no window
  title).
- Nothing while locked. A screenshot under the launcher shows the launcher, which can
  show recent file names. That is the user's own choice of key.
- The clipboard exception (the shell may set the selection without focus) is narrow:
  one sash_shell_v1 request, the shell only, image/png only.

### Tests

- **Headless:**
  - Print, Shift+Print and Alt+Print produce the expected pixels (goldens of a known
    scene at scales 1 and 2);
  - the window shot of a covered window is whole;
  - nothing is captured while locked;
  - the keys work under the launcher's exclusive keyboard and not while locked;
  - the chord table has no clash.
- **Release:** check-release.sh still finds no debug-capture marker. A new test proves
  that only the shell's connection can send the capture request (others: a protocol
  error for that client only).
- **Clipboard:**
  - the shell's privileged selection is offered to the focused client;
  - a marker in the PNG never reaches a log or bundle;
  - the M10 limits hold.
- **Portal:** on a private bus with the real xdg-desktop-portal (as portal.rs's tests
  do):
  - Deny returns response 2 (the frontend's code for a refusal);
  - Allow returns a URI to a regular file;
  - closing the dialog is Deny.
- **Privacy:** file names and paths never in logs. The notification text is the
  existing client-text path.

**Size (rough):**
- The built-in tool (sash-wm module, keys, protocol, shell UI, save, clipboard,
  notification) is about 1 500 to 2 000 lines.
- The portal's Screenshot backend is about 600, and the Access backend about 300 more.

---

## 3. Screen recording and sharing

### The pieces

- **The ScreenCast portal** (`org.freedesktop.impl.portal.ScreenCast`, plus
  RemoteDesktop later, not proposed):
  - the app asks the frontend;
  - the frontend asks the backend to `CreateSession`, `SelectSources` (monitor, window,
    cursor mode) and `Start`;
  - the backend returns PipeWire node ids and the app reads the stream from PipeWire.
  - Browsers (WebRTC), OBS and video-call apps all use this.
- **Who produces the PipeWire stream.** This is plan.md's open question, "Screen
  sharing", options A, B and C:
  - **A. A first-party portal backend with a privileged capture path** (recommended).
    - The **shell**, already the portal backend, produces the stream on a PipeWire
      thread beside its D-Bus thread.
    - sash-wm gives it frames through **ext-image-copy-capture-v1** (with
      ext-image-capture-source-v1's output and toplevel sources), advertised **only to
      the shell's role**.
    - sash-wm stays free of PipeWire and D-Bus (its rule: "sash-wm never connects").
    - Smithay 0.7 has no server for it, so sash-wm writes one on the generated code from
      wayland-protocols 0.32.13 (staging, already in the tree). The protocol is designed
      for this: damage, buffer constraints, dmabuf or shm, cursor sessions.
  - **B. sash-wm streams to PipeWire itself.** No capture protocol anywhere. But
    libpipewire inside the compositor: a PipeWire crash or hang takes the session down,
    and it is against "sash-wm never connects" in spirit (PipeWire is not D-Bus, but it
    is a session service). Not recommended.
  - **C. No screen sharing.** Video calls cannot share screens. This is today.
- Where the stream lives (A): the shell, or a separate first-party process. A separate
  process isolates PipeWire crashes from the dock, but it is a new binary. That is a new
  name on the closed list ("Do not create any other crate without asking"; a second
  binary of sash-shell, like sash-greeter, is possible). The proposal is the shell first,
  since it is restarted with backoff if it dies. A recording then stops, and the app sees
  the stream end.
- **dmabuf against shm.**
  - ext-image-copy-capture lets the client allocate. The shell would offer dmabuf (GBM,
    the formats sash-wm's dmabuf feedback lists) for zero-copy at 5120x1440, with shm
    as the fallback. The shell has no GBM today, which is a new system library use.
    Proposal: **shm first** (the shell already does shm), dmabuf second.
  - Rough cost (not measured): one 5120x1440 frame is 29.5 MB. At 30 fps shm that is
    about 0.9 GB/s of copies, readback included. Fine for a call at a lower size;
    dmabuf removes the readback.
  - PipeWire's SPA buffer negotiation supports both (MemFd and DmaBuf data types).
- **The pipewire crate.**
  - pipewire 0.10.1, MIT (its Cargo.toml).
  - Its sys crates (pipewire-sys and libspa-sys 0.10) build with **bindgen (runtime
    feature, so libclang at build time)** and **system-deps**, needing `libpipewire-0.3`
    >= 0.3 (pipewire-sys's manifest on docs.rs).
  - trixie ships libpipewire-0.3-dev **1.4.2-1**. It also needs libspa-0.2-dev and
    libclang-dev (trixie, to confirm in the container build).
  - None of these crates is in Cargo.lock today. cargo deny has never seen them, and
    their full list (bindgen pulls in clang-sys, cexpr, nom and others) is to be listed
    and run through deny before approval.
- **The consent dialog** (shown by the shell, which is privileged, on an overlay layer
  surface with exclusive keyboard):
  - "«App» wants to share your screen";
  - a choice of each monitor (a small live or frozen preview) or a window (from the
    window list the shell already has: icon and title, client text);
  - "Include the pointer" where the app allows it;
  - Share and Cancel, with Cancel the default.
  - Keyboard-complete.
  - `persist_mode` / restore tokens: **not honoured in v1** (always ask). The permission
    store's `screencast` table then stays empty.
- **The recording indicator.**
  - While any capture session is live (screencast, or an ext-image-copy-capture session
    other than a single screenshot), the dock shows an indicator in its right zone. It
    is drawn by the shell and cannot be hidden by apps.
  - Clicking it lists what is being shared and to whom (the app's name as the portal
    reports it), with **Stop** for each.
  - sash-wm knows how many capture sessions are live, because it serves them. The
    indicator is driven by **sash-wm's count**, sent to the shell in a sash_shell_v1
    event, not by the shell's own bookkeeping. A bug in the portal code cannot then hide
    a live capture. The shell is still the only capturer, so this guards against the
    shell's bugs, not against a hostile shell.
- **Window sharing.**
  - A toplevel source captures one window's surface tree, not what covers it.
  - A window that closes ends its stream.
  - The toplevel source (`ext_foreign_toplevel_image_capture_source_manager_v1`) takes
    an `ext_foreign_toplevel_handle_v1`. The shell already holds those handles: the
    window list is ext-foreign-toplevel-list through Smithay, shell-only
    (window_list.rs).
  - Whether popups and subsurfaces are included is not stated in the XML that was read.
    Proposal: the surface tree and its popups, never other windows.
  - The cursor is drawn into frames only with the `paint_cursors` option (read in
    ext-image-copy-capture-v1.xml), and a separate cursor session exists.
- **The lock screen.** While locked, frames stop (no new buffers). Proposal: the stream
  sends black or stalls, never the lock screen.

### Settings > Privacy, "Screen recording"

docs/privacy-updates-investigation.md (lines 107 and 146) says the row shows "Not
available" until a capture path exists.

With A built and "always ask", there is no lasting permission to list. The row would
show:
- **"Ask every time"** as a fixed explanation;
- **the apps sharing now**, with Stop (the same list as the dock indicator);
- optionally a count of apps that were allowed this session (not stored).

If restore tokens are honoured later, the row lists the apps in the `screencast` table
with "Forget", which deletes their token. That would be the "1 app" in the mockup. No new
setting is needed either way.

### ext-image-copy-capture-v1 for first-party tools only

- The same protocol serves the screenshot tool (section 2) and the stream. Section 2 does
  not need it, since sash-wm hands one memfd to the shell.
- It is never offered to third-party clients:
  - no OBS `wlrobs` path;
  - OBS uses the portal (its PipeWire capture source), which works with A.
- wlr-screencopy is not offered (an older protocol doing the same thing).
- Like data-control, any client holding it can watch everything, so it stays shell-only.

### Trust and privacy (recording and sharing)

- A capture protocol now exists. Like data-control, any client holding it sees
  everything, so it is shell-only and never offered to third-party clients. The proof is
  the privileged socket, as for layer-shell.
- What leaves the machine is up to the app (a video call). Sash's guarantees are:
  - the user picks what is shared, every time;
  - a visible indicator is driven by sash-wm's own count;
  - Stop is in the dock and in Settings.
- PipeWire in the shell: a hostile or buggy PipeWire client can only reach the streams
  the shell creates. The shell connects to the session's PipeWire as the user, as
  wpctl does today.
- App names, window titles and monitor names in the dialog are client text: never
  logged or recorded.
- Restore tokens (`persist_mode`) would let an app share again without asking. Off in
  v1.

### Tests

- **Protocol:**
  - only the shell's connection sees ext-image-copy-capture and
    ext-image-capture-source;
  - binding by guessing the name fails;
  - every protocol error case;
  - a frame of a known scene matches a golden (shm, and dmabuf when built);
  - damage is reported;
  - nothing is captured while locked;
  - a toplevel source of a covered window is whole.
- **Portal:** on a private bus with the real frontend:
  - Cancel returns 1;
  - Share returns a node id;
  - the stream's first frame matches;
  - closing the app's session stops the stream and the indicator.
- **PipeWire:** tests use a private PipeWire daemon (`pipewire` with a throwaway config
  under the test's runtime dir), never the owner's session. A test proves it.
- **The indicator:**
  - no frames without it;
  - Stop ends the session;
  - a shell crash ends every stream.
- **Measurement:** frame time with a 5120x1440 capture at 30 and 60 fps, shm and dmabuf
  (p50/p95/p99, frame-interval histogram), CPU of the shell.

**Size (rough):**
- The ext-image-copy-capture server in sash-wm is about 1 500 lines with tests.
- The ScreenCast backend, PipeWire producer, dialog and indicator in the shell are about
  2 500 to 3 000.
- dmabuf is about 600 more.

---

## Recommended order

1. **Screenshots, built-in** (Print, Shift+Print, Alt+Print). Small, no new crate, no
   third-party code, and it builds the release capture path, the shell's frozen-picture
   overlay and the clipboard exception that the rest reuses.
2. **Screenshot portal** (the dialog every time). Small, reuses step 1.
3. **Pointer constraints, relative pointer and wp_viewporter.** Small. Needed by games on Xwayland and
   native, so do it before or with X11.
4. **Xwayland (X1, then X2 clipboard, X3 HiDPI).** The largest, and it unblocks Steam,
   Wine, Java and old Electron.
5. **ext-image-copy-capture (shell only), then the ScreenCast portal with PipeWire**,
   shm first, then dmabuf, with the indicator and Settings > Privacy's row.

Rationale for 4 before 5:
- X11 apps are an everyday blocker.
- Screen sharing is needed for calls.
- 5 brings the only new third-party library (libpipewire) and the most new crates.

If the owner uses video calls daily, 5 can go before 4. They do not depend on each other.

## Summary table

| Feature | Approach | Size (rough, with tests) | Risk | Needs from the owner |
|---|---|---|---|---|
| Screenshots (built-in) | sash-wm renders offscreen in a new release module (not `capture`); the shell draws region selection, saves, copies and notifies | 1 500 to 2 000 lines | low: offscreen render already runs in release (blur) | 3 new keybind actions (Print, Shift+Print, Alt+Print; a new `Mods::Shift`); screenshot keys global (also under the launcher); sash_shell_v1 version bump (capture request, memfd event); a clipboard exception (the shell may set the selection without focus); check-release.sh change for the new module; the cursor left out |
| Screenshot portal | Screenshot and PickColor in the shell's portal backend, plus the Access backend so consent is first-party | about 900 | low | sash.portal and sash-portals.conf entries; Access served by the shell (it replaces gtk's dialogs for Camera too); a "Screenshots" list in Settings > Privacy (read and remove from the permission store) |
| Pointer constraints, relative pointer, viewporter | Smithay 0.7's modules | about 600 | low | approval (new globals, open to every client) |
| X11 apps | Smithay X11Wm (feature `xwayland`), one shared Xwayland started at login and restarted when it exits, no abstract socket | X1 2 500 to 3 500; X2 800; X3 300 | medium: X11 parsing in the compositor; X apps can spy on X apps (inherent) | the `xwayland` feature and its crates; Xwayland found via `PATH=/usr/bin` plus a root-owned check (the letter of the PATH rule); clipboard choice (sash-wm moves X11 selection bytes, or no X11 clipboard at first); X11 windows' focus rule (`_NET_WM_PID` untrusted); DISPLAY to the shell (sash_shell_v1 bump); trixie package `xwayland` |
| Alternative: xwayland-satellite | separate client; needs wp_viewporter | sash-wm side about 800 (viewporter) | medium: third-party MPL-2.0 binary not in Debian, shipped by Sash | shipping it ourselves; viewporter |
| Screen sharing | plan.md option A: ext-image-copy-capture-v1 for the shell only, the shell as ScreenCast backend producing PipeWire (shm, then dmabuf) | 4 000 to 5 000 | medium: libpipewire in the shell (a crash stops the dock until restart); a capture protocol exists (shell-only) | answer plan.md's open question (A); new privileged globals; pipewire crates; trixie dev packages; the dialog, always asking (restore tokens off); the dock indicator; the Settings row text; whether PipeWire lives in the shell or a second sash-shell binary |

Design values: the region selector, the screenshot and screen-share consent dialogs
and the dock's recording indicator have no values in docs/design.md. They are owner
asks before building ("ask before adding one").

## New crates and packages for approval

**Crates** (none is in Cargo.lock today unless noted; each to be run through cargo deny
with its full tree before approval):

| Crate | For | Licence | Note |
|---|---|---|---|
| Smithay feature `xwayland` | X11 | MIT | adds encoding_rs (MIT/Apache-2.0, new) and scopeguard (MIT/Apache-2.0, new); x11rb and x11rb-protocol (MIT/Apache-2.0) already in Cargo.lock |
| x11rb as a dev-dependency of sash-wm | an X11 test client | MIT/Apache-2.0 | test builds only |
| pipewire 0.10.1 | the ScreenCast stream (shell) | MIT | needs libspa 0.10, pipewire-sys 0.10, libspa-sys 0.10 |
| pipewire-sys and libspa-sys 0.10 | FFI | MIT (workspace, to confirm) | build: bindgen (runtime feature, so libclang), system-deps |
| bindgen, clang-sys, system-deps and their trees (cexpr, nom, regex, ...) | build-time only | mostly MIT/Apache-2.0/BSD (to confirm with deny) | build dependencies; none in the shipped binary |

No crate is needed for screenshots: png 0.18 is already in sash-wm and sash-ui.
ext-image-copy-capture comes from wayland-protocols 0.32.13, already in the tree.

**Debian 13 trixie packages:**

| Package | Version in trixie | For |
|---|---|---|
| xwayland | 2:24.1.6-1 | running X11 apps (the .deb's Depends or Recommends, when packaging resumes) |
| libpipewire-0.3-dev | 1.4.2-1 | building the shell with PipeWire |
| libspa-0.2-dev | to confirm (pipewire source) | building |
| libclang-dev | to confirm | bindgen at build time |
| pipewire, wireplumber (runtime) | 1.4.2 (pipewire) | already needed by the Sound page (wpctl) |
| xdg-desktop-portal | 1.20.3+ds-1 | already used for the Settings portal |

xwayland-satellite (option B only) is **not in Debian**.

**Not verified here, to check when built:**
- the bindgen and libclang build in the trixie container;
- pipewire-rs 0.10 against PipeWire 1.4.2's headers;
- Alt+Print's keysym on hardware;
- the cost of a per-app Xwayland;
- other compositors' X11 handling.
