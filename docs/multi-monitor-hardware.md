<!-- SPDX-License-Identifier: Apache-2.0 -->
# Several displays on the real machine (multi-monitor M2 and M3, checklist)

For the owner, on the daily machine. **Run by the owner, never by Claude**, with
tools/stage-c.sh from a text console, like docs/m9-stage-c.md. Everything in M2 and M3
was built and tested headless only (unit tests with made-up connectors and the N-output
harness); nothing here has run on a real display yet.

What the read-only probe found (`python3 -I tools/drm-probe.py`, 2026-12-20): one GPU
(`/dev/dri/card1`, nvidia-drm, atomic, 256x256 cursor planes); **HDMI-A-1 (connector
774) connected**, 800x330 mm, 37 modes (3440x1440@60 preferred, 3440x1440@100,
3840x2160@60, ...); **DP-1, DP-2 and DP-3 (connectors 779, 783 and 787) free**; four
CRTCs (201, 378, 555 and 732). (The probe also met `/dev/dri/card0`, the other GPU:
the kernel handed it DRM master because nothing held it, so the probe dropped master
at once and asked nothing, as it is built to.)

What to expect from the rules:

- Displays are driven in connector order: **HDMI-A-1 (774) is always first, so it stays
  the primary** (the dock's tray, banners, the desktop items, the login screen); a
  display on DP-1 (779) is monitor 2, to the right of it, tops aligned.
- Each display gets its own CRTC (HDMI keeps the one it has; the next free one in the
  device's order for the next), its own mode by the M9 rule, its own pacing, cursor
  plane, flip watchdog and night light ramp. The cursor is drawn only on the display
  under the pointer.
- Before anything is committed, every mode is tested on its own and then, with two
  displays, in one combined TEST_ONLY commit of both (the link and memory bandwidth
  for two displays). A refused combined commit tries the newer display's next mode;
  the first display never changes because of the second. If the driver refuses even a
  combined commit of one display that passed alone, the log says `combined test
  commits do not work on this driver; each display is tested on its own` (a result to
  send me, not a failure).
- Unplugging a display while another is lit removes its output: its workspaces (with
  their windows, trees and floating rectangles) move to the primary, before its empty
  workspace. Plugging the same connector back in the same session brings them back.
- The last lit display is never removed: pulled, it goes dark and the windows stay,
  as before (docs/m9-stage-c.md, runs 4 and 5).
- Settings > Displays still shows only the primary (the arrangement and per-display
  page are M4). The state file (`~/.local/state/sash/settings`) now keeps each
  display's mode, scale and orientation as `monitor.HDMI-A-1.mode=...` lines; on the
  first start the plain `monitor.mode`, `.scale` and `.transform` are copied to
  HDMI-A-1's lines (the plain lines stay, as the primary's alias).

Prepare, the escape steps and the log: exactly as in docs/m9-stage-c.md ("Prepare
first", "If the screen stays black or frozen"). Build the debug binary first
(`cargo build -p sash-wm`) and install the current shell (tools/install-sash.sh) so
each display gets its dock. After every run, send me the log the tool printed.

## Run 1: one display, nothing changed (60 seconds)

The single-display path must be exactly as before.

```sh
tools/stage-c.sh 60 mm1
```

- [ ] The log has one `mode candidates connector="HDMI-A-1"` line and one `output
  connector="HDMI-A-1"` line; no `combined test` line.
- [ ] The picture, the arrow, windows, Ctrl+Alt+F1 and back, and Super+Shift+E behave
  as in docs/m9-stage-c.md run 2.
- [ ] `grep monitor ~/.local/state/sash/settings` shows `monitor.HDMI-A-1.mode`,
  `.scale` and `.transform` lines only if a mode, scale or orientation had been kept
  before (else none yet).

## Run 2: the same monitor on HDMI and DP at once (120 seconds)

Connect a second cable from DP-1 on the card to the monitor's DisplayPort input (the
monitor shows one input at a time; its input button switches between the two heads).

```sh
tools/stage-c.sh 120 mm2 -- kitty --config NONE
```

- [ ] The log has `mode candidates` and `output` lines for **HDMI-A-1 first, then
  DP-1**, each with `mode candidate passed its test commit`; with two displays, either
  no `combined test` line at all or `combined test commits do not work on this
  driver`.
- [ ] On HDMI: kitty and the dock as usual. **Switch the monitor's input to
  DisplayPort**: the wallpaper and a dock of its own (no tray), no windows.
- [ ] Back on HDMI: Super+Shift+Right with kitty focused moves it to the other display
  (it disappears here). Switch the input to DP: kitty is there. Super+Ctrl+Left moves
  the focus back to HDMI's display.
- [ ] Night light, if set to on in Settings, warms both inputs.
- [ ] Ctrl+Alt+F1 and back to the run's VT: both heads come back (check each input).
- [ ] Super+Shift+E quits; the console is back on HDMI.

## Run 3: a dummy plug as the second display (120 seconds)

With an HDMI or DP dummy plug (a "headless display emulator") in DP-1 (or a free port)
instead of the second cable:

```sh
tools/stage-c.sh 120 mm3 -- kitty --config NONE
```

- [ ] The log has an `output` line for the dummy's connector, at the mode the M9 rule
  picks from what the dummy offers.
- [ ] The pointer leaves HDMI's display at its right edge (it disappears) and comes
  back.
- [ ] Super+Shift+Right moves kitty onto the dummy (it disappears); Super+Shift+Left
  brings it back.

## Run 4: pulling one cable while two are driven (120 seconds)

Two displays as in run 2 or 3.

```sh
tools/stage-c.sh 120 mm4 -- kitty --config NONE
```

1. Super+Return for a second window (foot); move it to the second display
   (Super+Shift+Right). Note the windows on HDMI.
2. **Pull the second cable (DP-1 or the dummy).** Wait 5 seconds.
3. **Plug it back in.** Wait up to 10 seconds.

- [ ] After the pull, the log has `udev event`, `connector probed connector="DP-1"
  state=Some(Disconnected)`, `display unplugged: its output is removed` and
  `monitor removed: its workspaces move to the primary`; foot is now on HDMI, on a
  workspace of its own before the empty one (Super+Tab shows it); kitty did not move.
- [ ] After plugging back: `a display was connected: mode candidates`, `output added`,
  `monitor added`, `its workspaces came back`; foot is back on the second display.
- [ ] No crash; the mouse and typing work throughout.

## Run 5: pulling HDMI while two are driven (120 seconds)

As run 4, but **pull the HDMI cable** (the monitor stays on DP: switch its input).

- [ ] The log has `display unplugged` for HDMI-A-1; DP-1 is now the primary: the
  windows of HDMI's display are on it, its dock gets the tray.
- [ ] HDMI back: `output added` for HDMI-A-1; it is the primary again (connector
  order); its workspaces return to it.

## Run 6: the monitor off and on with two heads (120 seconds)

Two heads on the same monitor (run 2's cables). **Turn the monitor off** with its
power button, wait 10 seconds, turn it on.

- [ ] If the monitor drops hotplug when off (as it did in M9 run 4), both connectors go:
  the log has `display unplugged` for one of them and `display disconnected: rendering
  stops, windows are kept` for the last one, then `output added` and `display
  connected again: full modeset` at power-on; every window is back where it was.
- [ ] If it keeps hotplug, nothing happens in the log; rendering goes on.

## Run 7: idle screen off with two displays (owner's Power settings)

Set Settings > Power > Screen off to 1 minute before the run; run 2's setup.

- [ ] After a minute without input both heads go dark (`screen off` once per
  connector); a key brings both back (`screen on: full modeset` per connector).

## What to send me

The logs of every run, and for each unchecked box what happened instead. Nothing here
runs in a VM (VM runs are paused); until these runs, M2 and M3 are "built, not
verified on hardware".
