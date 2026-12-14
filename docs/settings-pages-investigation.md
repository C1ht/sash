# Settings: the remaining pages (investigation, 2026-12-14)

The Settings investigation (docs/settings-investigation.md, accepted 2026-12-13) left
these for later, each "after its own investigation or milestone": night light, idle
and power, scale, arrangement, per-app volume, app permissions, editing keybinds. This
is that investigation: what each needs, what it touches, new settings (the list is
closed, so each is a question), risks, and a proposed order. No code.

## What exists today

- sash-wm has no gamma control, no idle handling (no ext-idle-notify, no
  idle-inhibit, although CLAUDE.md's trust rule already says idle-inhibit stays open
  to every client), no fractional scale and no viewporter; one output (M9).
- Smithay 0.7 offers `idle_notify`, `idle_inhibit`, `fractional_scale` and
  `viewporter`; the drm crate (0.14) reads and sets a CRTC's gamma ramp (the legacy
  call; the atomic `GAMMA_LUT` property needs a property blob).
- sash-ui already lays out and draws at 1, 1.5 and 2 (goldens at all three).
- Settings starts programs by absolute path; Software runs `/usr/bin/flatpak`.

## Each page

| Page | What it needs | New settings | Size | Risks |
|---|---|---|---|---|
| Per-app volume | Streams from `wpctl status` (already used for the devices), `wpctl set-volume` and `set-mute` on a stream id; a list on the Sound page, refreshed while it shows | none | small | Stream and app names are client text; streams come and go (ids are not stable) |
| Night light | sash-wm warms the output: either the CRTC gamma ramp (free, but not every driver has one; NVIDIA's proprietary driver is the open question for your machine) or a final colour pass in the renderer (works everywhere, costs a pass and stops direct scan-out while on). A schedule from fixed times (no location, so no sunset) | `night_light` (off, on, scheduled), `night_light.from` and `.to` (pickers in 30 min steps, default 20:00 and 07:00), `night_light.warmth` (3 to 5 stops, e.g. 4500 K, 4000 K, 3400 K) | medium | Screenshots and the debug capture must show what is drawn without the tint (or say so); a gradual fade in and out is an animation (the toggle "Animations" applies) |
| Idle and power | ext-idle-notify and idle-inhibit in sash-wm (a video player keeps the screen on); screen off through DRM (the connector's DPMS or the CRTC off, as the cable-pull path); sleep through `/usr/bin/systemctl suspend` (as power off and reboot); battery level and charging from UPower on the Power page | `power.screen_off` (never, 1, 2, 5, 10, 15, 30 min; default 10), `power.sleep` (never, 15, 30, 60, 120 min; default never) | medium–large | **There is no lock screen yet** (ext-session-lock is on the privileged list, nothing uses it): sleeping or blanking without one leaves the session open to whoever wakes the machine. Proposed: a lock screen first, or sleep off until it exists |
| App permissions | For Flatpak apps: the sandbox's grants as Software already reads them (files, network, devices) changed with `flatpak override --user`, and the portals' permission store (camera, microphone, location, background, notifications) over D-Bus (`org.freedesktop.impl.portal.PermissionStore`) | none | medium | Settings would need Software's flatpak code: a new dependency between crates (asked), or moved into sash-ui (as the desktop files were), or the toggles live on Software's app page and Settings only links there. Overrides take effect at the app's next start |
| Editing keybinds | The keybind table is compiled in, with collision tests and docs/keybinds.md generated from it. Editing needs: a stored format for overrides, validation (no collisions, the global and recovery chords fixed), a "record the next chord" request in the settings protocol (sash-wm eats modifier chords before Settings sees them), and docs/keybinds.md as defaults only | `keybinds` is on the list already | large | A bad binding must never trap the keyboard: the global chords (VT switch, quit, recovery) are not editable |
| Scale | fractional-scale-v1 and viewporter in sash-wm; drawing every surface, bar, outline and blur at a fractional scale; sash-ui clients asking for their scale; the cursor at scale; input coordinates | under `monitors` | its own milestone | Every golden and rectangle rule at 1.5 and 2 on the real path (the per-edge rounding rules exist from M18a) |
| Arrangement | More than one monitor: outputs, per-monitor layouts, the dock and the launcher per monitor, moving windows between them, hotplug | under `monitors` | its own milestone (larger than M9) | Out of scope since M9 |

## Proposed order

1. **Per-app volume** (small, no new setting, no new trust).
2. **Night light**, after one hardware check: does your NVIDIA driver take a gamma
   ramp? If yes, the ramp; if not, the colour pass.
3. **A lock screen, then idle and power.** The lock screen is its own investigation
   (ext-session-lock, the password check through PAM or polkit, what shows while
   locked); screen off and sleep come after it.
4. **App permissions**, with the toggles on Software's app page (it already reads the
   grants) and the Privacy page listing apps with a button to each; the portal
   permissions there too.
5. **Editing keybinds.**
6. **Scale**, then **arrangement**, each a milestone with its own plan.

## Decisions for the owner

1. The order above, and especially: a lock screen before screen off and sleep?
2. Night light: the settings proposed (keys, the stops, the schedule from fixed
   times)?
3. Idle and power: the settings proposed (keys, stops, defaults: screen off after 10
   min, sleep never)?
4. App permissions: the toggles on Software's app page with Settings linking there,
   or a page in Settings (then: a dependency from sash-settings on sash-software, or
   the flatpak code moved into sash-ui)?
5. Editing keybinds: which chords stay fixed (proposed: VT switch, quit, the recovery
   terminal, mod+F11 in debug builds)?
