<!-- SPDX-License-Identifier: Apache-2.0 -->

# Settings: what is missing (investigation, 2026-12-13)

The owner asked for a comprehensive Settings app: "Bluetooth pairing, displays, audio
(choosing which are default), default apps etc etc". This is a new area, so this
report comes first; nothing is built. The decisions needed are listed at the end.

## Where Settings is today

| Page | Today | Empty or "not available" |
|---|---|---|
| Network | Wi-Fi on/off, networks, connect (with password), saved for the user only | wired, VPN, hidden networks, forget, details (IP) |
| Bluetooth | power, paired devices, connect/disconnect | **pairing new devices**, forget a device |
| Displays | nothing ("Nothing can be set here yet") | everything |
| Sound | output and input volume, mute | **choosing the default output and input**, per-app volume |
| Appearance | theme, accent, glass, blur, icon theme, font, wallpaper | (complete to the mockup) |
| Desktop and dock | dock position, new windows, focus follows, dim, animations | (complete) |
| Notifications | who shows notifications | per-app settings |
| Apps | nothing | **default apps**, startup apps |
| Users | nothing | account name and picture, password |
| Privacy | nothing | recent files, app permissions |
| Keyboard and mouse | layout, repeat, pointer speed, natural scrolling, tap, cursor size | shortcut list |
| Storage | nothing | disk usage, drives |
| Updates | nothing | updates |
| About | Sash version | computer name, hardware, system |

## What each missing part needs

Services were checked on the development machine with read-only `busctl list` only.
Present: BlueZ, NetworkManager, AccountsService, UDisks2, UPower, polkit, hostname1,
timedate1, locale1, logind; PipeWire with WirePlumber (`/usr/bin/wpctl`). Not present:
PackageKit, fwupd, power-profiles-daemon. No new crate is needed for any row below
(zbus is already in; `serde_json` is not in the tree, which is why the sound rows
use `wpctl` text and not `pw-dump`'s JSON).

| Feature | How | New setting? | Polkit agent? | Size | Risk / notes |
|---|---|---|---|---|---|
| **Bluetooth: pair a new device** | BlueZ: `Adapter1.StartDiscovery`, `Device1.Pair`, `Trusted = true`; an `org.bluez.Agent1` object registered by Settings (`AgentManager1.RegisterAgent`) answers "confirm this code" (passkey shown, Confirm/Cancel buttons) and "type this PIN" | no | no (BlueZ's bus policy lets the user's session do it) | medium | Names of nearby devices are untrusted (anyone can name a device anything): client text, never logged. The agent lives only while Settings is open; a device asking to pair while Settings is closed is refused (known limit). |
| Bluetooth: forget a device | `Adapter1.RemoveDevice` | no | no | small | Destructive and cannot be undone (it must be paired again): a confirmation. |
| **Sound: default output and input** | `wpctl status` lists sinks and sources with ids; `wpctl set-default <id>` | no | no | small–medium | Device names are client text. `wpctl status` is human text, not a stable format: parsed defensively with a test on recorded output; the extra wpctl commands are added to the module's short allowed list. |
| Sound: per-app volume | streams from `wpctl status`, `wpctl set-volume <stream id>` | no | no | medium | App names are client text. Optional; proposed for later. |
| **Default apps** | the freedesktop MIME Apps spec: `[Default Applications]` in `~/.config/mimeapps.list`; one picker per role (web browser, email, files, music, video, pictures, text, terminal), choices from the installed .desktop files that declare those types. The rules already live in sash-ui (moved there for Files). | asked: it is a user file every desktop shares, not a compositor setting | no | medium | The file is rewritten atomically, keeping every line Settings does not own. Terminal has no settled standard (xdg-terminal-exec is a draft); proposed: only the roles with a MIME type, terminal later. |
| Startup apps | XDG Autostart: `~/.config/autostart/*.desktop`, started by sash-shell at login (it already launches apps cleanly) | asked: Sash starts nothing at login today | no | medium | Starting programs at login is a new behaviour; `Hidden=true` turns a system entry off. |
| **Displays, one monitor** | resolution and refresh rate: sash-wm sends the connector's modes over sash-settings-v1; Settings picks one; sash-wm validates it (TEST_ONLY, as at startup) and applies it; it goes back on its own after 15 s unless "Keep" is pressed (undo, not a dialog) | "monitors" is on the closed list, but **the M9 rule says mode selection has no setting**: the owner decides | no | large (sash-wm, protocol, Settings) | The nested backend has no modes (the page shows the window size only). A bad mode must never leave a black screen: the revert timer runs in sash-wm, not Settings. |
| Displays: scale | needs fractional-scale and viewporter (roadmap item 4); sash-wm draws at scale 1 today | under "monitors" | no | its own milestone | Not before that milestone. |
| Displays: arrangement | needs more than one monitor (out of scope since M9; a milestone of its own) | under "monitors" | no | its own milestone | Not before that milestone. |
| Displays: night light | DRM `GAMMA_LUT` in sash-wm | **new setting** | no | medium | Asked. |
| Users: name and picture | AccountsService `SetRealName`, `SetIconFile` (polkit "change own user data", usually allowed without a password) | no | usually no | small | Picture from the existing gallery (no file picker). |
| Users: password, other accounts | AccountsService with admin rights | no | **yes** | — | Needs a polkit agent: a trust question of its own (an agent shows a password prompt for any program that asks). |
| Date and time | timedate1: time zone, automatic time | 24-hour clock would be a **new setting** (the dock's clock) | **yes** (`auth_admin_keep` here) | small once there is an agent | No page in the mockup: adding one is asked. Read-only display possible without an agent. |
| Power | UPower: battery level; screen off and suspend after idle need idle handling in sash-wm | **new settings** (idle times) | no | medium–large | No page in the mockup; power profiles need power-profiles-daemon (absent). |
| Network: forget, details, wired | NetworkManager (`Delete`, `Ip4Config`, wired devices) | no | no for the user's own connections | small–medium | Forget: destructive, a confirmation. VPN: later. |
| Privacy: recent files | clear `recently-used.xbel` and the launcher's recents | no | no | small | Clear is destructive: Undo for a few seconds (the file kept until then). |
| Privacy: app permissions | the portal PermissionStore (present) | no | no | medium | Later. |
| Keyboard: shortcuts | a read-only list from the keybind table (the same data as docs/keybinds.md) | no (editing keybinds is on the list, but large) | no | small | Editing: later. |
| Storage | disk usage by `statvfs`; drives from UDisks2 (already approved for Files) | no | no | small | Read-only. |
| About | computer name (hostname1), CPU and memory (/proc), graphics (the DRM device), system (/etc/os-release) | no | renaming needs one | small | Read-only. |
| Updates | PackageKit (absent here, optional on Debian) | no | yes | — | Proposed: leave the page saying updates come from the system's package manager, or remove the page. |

## The polkit agent

Changing the time zone, the computer name, a password or another account needs a polkit
authentication agent: the program that shows "type your password" when a system
service asks. Sash has none (Wi-Fi networks are saved for the user only for that
reason). An agent is trust-sensitive (it must only ever show its prompt in a surface
other clients cannot draw over or read) and it is a separate investigation. Until then
those rows show the current value read-only.

## Proposed order

Each step a report and a STOP, as usual. The tests use stand-in services on private buses
(never the owner's buses), as the existing D-Bus code does.

1. **S1, no new settings, no sash-wm changes:** Bluetooth pairing and forget; the default
   sound output and input; Network forget and details; Storage; About; the keyboard
   shortcut list; clearing recent files.
2. **S2, default apps** (and startup apps, if approved).
3. **S3, Displays for one monitor:** resolution and refresh with the automatic revert,
   if the owner lifts the M9 "no mode setting" rule.
4. **Later, each after its own investigation or milestone:** the polkit agent (then
   Date and time, passwords, the computer name), night light, idle and power, scale
   (fractional scale), arrangement (more than one monitor), per-app volume, app
   permissions, editing keybinds.

## Decisions for the owner

1. Start with S1 as listed?
2. Default apps: may Settings write `~/.config/mimeapps.list` (the standard file other
   desktops and apps read)? Startup apps: should Sash start XDG autostart entries at
   login (a new behaviour)?
3. Displays: lift the M9 rule ("mode selection, no setting") so the resolution and
   refresh can be chosen under "monitors", with sash-wm's 15 s automatic revert?
4. New pages not in the mockup (Date and time, Power): wanted? And new settings (24-hour
   clock, night light, idle times): wanted?
5. The polkit agent: investigate it next, or leave password and system-wide changes out?
6. Updates: keep a page that only explains, or remove it?
