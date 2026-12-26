# Sash: where it stands

A short overview, as of 2026-12-03. The detailed record (every rule, measurement and
owner decision) stays in docs/plan.md and CLAUDE.md; this file only summarises it.

## What Sash is

A Wayland desktop environment in Rust, targeting Debian 13 (trixie). Crates:

| Crate | What it is |
|---|---|
| sash-wm | the compositor (Smithay 0.7.0): tiling and floating, decorations, DRM/KMS |
| sash-ui | the first-party toolkit: CPU drawing into wl_shm, widgets, an app runtime |
| sash-text | shaping, glyph cache, rasterisation (DM Sans and JetBrains Mono bundled) |
| sash-theme | the colour tokens of docs/design.md, dark and light |
| sash-shell | the dock, the launcher and the wallpaper (one process) |
| sash-settings | the Settings app |

## Done

### The compositor (milestones M1 to M19, all tagged m1 ... m19c)

- **Base:** nested (winit) and DRM/KMS backends; xdg-shell; shm and dmabuf buffers;
  cursor themes (Adwaita); popups; clipboard and drag and drop (with privacy limits:
  no clipboard managers); layer-shell for first-party panels only.
- **Window management:** exactly two modes, BSP tiling and floating, per window,
  lossless toggling, float all / tile all; snapping (halves, quarters, maximize),
  fullscreen; tiled resize; gaps (outer 13, inner 8); rounded corners; server-side
  title bars (close, maximize, minimize; centred titles); the dim on unfocused windows.
- **M19:** focus follows the pointer (sloppy, with holds and a typing guard); new tiled
  windows open at the pointer (diagonal zones, 23.6% centre box, 50:50 splits); the
  minimum tile 233 x 144 with the shrink rule; a dragged tile drops back into the tiling
  where it is released.
- **Safety and trust:** privileged protocols only for programs sash-wm starts itself
  (proven by the socket, never by a pid or a path); renderer recovery; VT switching;
  a debug recorder and replays; release builds proven free of debug-only code.

### The usable desktop (2026-12-02, steps D1 to D7 and D10; not tagged yet)

- **D1** `.desktop` file parsing and lookup (sash-shell's library).
- **D2** privilege roles (the shell, Settings); the shell's window list and the native
  protocol `sash_shell_v1` (window state, activate, close, minimize, start Settings,
  log out, the launcher's dismiss grab); xdg-activation tokens; minimize.
- **D3** sash-shell: the dock (pinned and running apps, indicators, minimized windows,
  the clock) and the wallpaper; sash-wm starts it and restarts it.
- **D4** the launcher: search, pinned grid, all apps, Power (with confirmation for
  power off and restart). Redrawn to the mockup 08 on 2026-12-12: recent files (the
  standard recently-used list) in place of Recent, Files, Downloads and the Settings
  pill; the account in the footer.
- **D5/D6** the settings protocol `sash_settings_v1` and sash-wm's private state file;
  every setting sash-wm honours (appearance, accent, dim, dock position, wallpaper,
  default mode, focus follows the pointer, keyboard layout and repeat, cursor size,
  pointer speed, natural scrolling, tap to click); PNG and SVG wallpapers (JPEG too
  since 2026-12-12) decoded by the shell, never by the compositor.
- **D7** the Settings app: a page per group, a picker per setting, applied at once.
- **D10** proof in a Debian 13 VM with the release builds: the desktop scenario passes
  7 of 7 and the full scenario 38 of 38; screenshots looked at.
- **Panels from the mockups (2026-12-12, uncommitted):** the launcher, the dock, its
  quick settings and calendar popovers and Settings drawn to the mockups 08, 09, 11,
  12 and 13; real background blur in sash-wm (sash_blur_v1); the settings glass, blur
  strength, icon theme and interface font; D-Bus pages and controls shown unavailable
  (docs/plan.md, "Panels from the mockups"). Not run in the VM yet.
- **B1 (2026-12-12, uncommitted):** volume, the microphone and the Sound page through
  wpctl; brightness through logind on laptops; zbus 5.19 in sash-shell only
  (docs/plan.md, "B1"). - **B2 (2026-12-12, uncommitted):** Wi-Fi through NetworkManager: the quick settings
  tile, the Settings Network page (join with a password, saved for the user only).
- **B3 (2026-12-12, uncommitted):** Bluetooth through BlueZ: the quick settings tile,
  the Settings Bluetooth page (paired devices, connect, disconnect; no pairing yet).
  B4a (notifications: the server, banners, Do not disturb, the Settings page) and
  B4b (the list in the calendar popover): built (2026-12-13, uncommitted).
- **Launcher (2026-12-13):** 843 x 712, wider than a dock with a few apps.
- **Focus (2026-12-13):** apps started from the launcher by keyboard take focus
  (the typing guard no longer counts key releases; Settings counts as a launch).
- **Launcher (2026-12-12):** about 30% smaller (691 x 680).
- **Launcher fix (2026-12-12):** it opens every time from the keyboard.
- **Fixes found on the way:** renderer retries skipped under load; float-all letting a
  shrink-floated window return; a banded default wallpaper; launches failing when
  $HOME was missing; the VM image build hiding a failed build.

### Checks

`tools/check-all.sh` passes on e51b1be (the latest commit): 599 debug, 592 release and
628 debug-record tests; cargo deny, crate boundaries, the release check (trixie glibc
floor 2.39), check-clients and the similarity check pass. The fresh clone passed on
0550c59. Nothing has run on real hardware since the shell was added.

## To do

### Waiting for the owner

1. **Try it on real hardware** (stage C, run by the owner):
   `cargo build -p sash-wm -p sash-shell -p sash-settings`, then from a text console
   `SASH_DEBUG_PROGRAM_DIR="$PWD/target/debug" tools/stage-c.sh 300 desktop1`. The
   launcher's Settings button needs `/usr/bin/sash-settings` (root-owned, sudo).
2. **JPEG wallpapers**: approved 2026-12-12 (zune-jpeg, uncommitted); the side cap
   (16384, 1 GiB decoded) is a proposal to lower (docs/plan.md, "Adding a wallpaper").
3. **Screen readers** (AccessKit) bring a D-Bus stack: approve, or keep as a known
   limit? The accessibility tree and keyboard navigation already exist.
4. **CLAUDE.md** does not record the usable-desktop decisions yet (needs approval).
5. **Tags** for the green commits: d1fb955 (D2), e7c2af0 (D4), be7882c (D5/D6),
   0efc991 (D7), e51b1be (D10 and the final fixes).
6. **Review the decisions** made under the 2026-12-02 mandate (docs/plan.md, "Usable
   desktop": decisions 1 to 10), and the three keybinds added without asking: mod+Space
   (launcher), mod+M (minimize), mod+Shift+Return (restart the shell).

### Next steps (not started)

- **D8** snapped groups in floating mode: snapped windows share edges like tiles
  (behaviour schematic, diagram 3); halves, thirds and quarters.
- **D9** shadows and grain (the blur is built: "Panels from the mockups").
- **Packaging:** paused (owner, 2026-12-13): no .deb for now; the focus is on making
  Sash work well first. When it resumes: the binaries root-owned in /usr/bin, the
  Wayland session file for display managers, the fonts' licences.
- **Later shell features:** the tray, notifications, volume and network (the D-Bus
  investigation is written, docs/dbus-investigation.md, waiting for the owner); workspaces; multi-monitor.
- **Known limits:** automatic appearance means dark (no source yet); English day and
  month names in the clock; no IME; no transparency setting until blur exists; tiled
  windows show no title; real icons replace the stand-in plates when a designer makes
  them; xdg-shell conformance limits of Smithay 0.7 (docs/plan.md).
