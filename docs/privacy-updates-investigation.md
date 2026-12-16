<!-- SPDX-License-Identifier: Apache-2.0 -->

# Settings: privacy and updates rows from the new mockups (investigation, 2026-12-16)

The owner's new Settings mockups (`42-settings-system`, `43-settings-updates-about`)
add rows that Sash has nothing behind yet. The owner asked for "all built now"; this
report says, row by row, what backend each one needs, what can honestly be built now,
the privacy and trust risks, a recommendation and a rough size. No code. Each new
toggle is a new key on the closed settings list, so each one is marked **asked**.

The mockup text, for reference:

- Privacy and security, "Screen lock": "Lock after 5 minutes", **"Lock when the
  computer goes to sleep"**, with the line "Ask for the password to change settings
  like these".
- **"What apps may use"**: Location "Off", Camera "2 apps", Microphone "3 apps",
  Screen recording "1 app".
- "This computer": disk encryption, firewall (other reports), **"Remember recently
  opened files"**, **"Send crash reports — Anonymous, and only after a crash"**.
- Updates, **"System and app updates in one place."**: "2 updates are ready", "Checked
  today at 14:05. 308 MB to download.", Check again, Update all; rows "System — Security
  fixes. Needs a restart to finish. 212 MB" and "Discord — From the App store — 96 MB";
  "Automatic updates": Look for updates (Every day), When updates are found (Download,
  then ask), Restart to finish (Never while something is unsaved / Ask me first);
  "Recently installed" with a full history.
- The sidebar's account card: the user's name and **"Account and sync"**.

## What exists today

- Settings > Privacy: `software.online`, `calculator.online`, and "Clear recent files"
  with Undo (sash-settings/src/app/system.rs). Settings > Updates: one line, "Sash and
  the rest of the system are updated by the system's package manager, such as apt."
- Software (sash-software/src/flatpak.rs) runs `/usr/bin/flatpak --user` on a worker:
  installed apps, updates (`Reply::Updates`), install, remove, and the sandbox read
  from the metadata (`Permissions`: network, files, devices). It changes no permission
  yet. sash-settings does not depend on sash-software.
- sash-shell is already the portal's **Settings** backend
  (`org.freedesktop.impl.portal.desktop.sash`); sash-shell/data/sash-portals.conf sends
  every other portal interface to `gtk`.
- The polkit agent (P1) is built in sash-shell/src/polkit; it has not run against a real
  polkitd (docs/plan.md, "P1").
- sash-shell locks before sleep: a logind `delay` inhibitor, `PrepareForSleep(true)`,
  lock, then release (sash-shell/src/system/session.rs; owner, 2026-12-14).
- No Sash app writes `recently-used.xbel`: sash-ui/src/recent_files.rs only reads it
  (its public functions are `path`, `load`, `load_newest`, `parse` and the default-app
  helpers); the launcher's Recent and Files' Recent (sash-files/src/io.rs) show it, and
  Settings only clears it.
- Users is a "not available" page (`Missing::Services`); the account card already
  opens it. Login and the greeter read AccountsService for names and pictures.
- The Text Editor's panic hook prints only where a panic happened, never its message
  (it can quote the user's text). It is the only `set_hook` in the workspace; the other
  binaries use Rust's default hook.
- sash-wm offers no screen-capture protocol and has no Xwayland (no xwayland feature or
  code in sash-wm): today **no client can capture the screen at all**.

## Debian 13 (trixie) packages (read in a debian:trixie container)

| Package | trixie | Notes |
|---|---|---|
| xdg-desktop-portal | 1.20.3 | the frontend; ships xdg-permission-store (`org.freedesktop.impl.portal.PermissionStore`) |
| xdg-desktop-portal-gtk | 1.15.3 | implements Access, Account, AppChooser, DynamicLauncher, Email, FileChooser, Inhibit, Lockdown, Notification, Print, Settings. **No ScreenCast, no Screenshot** |
| xdg-desktop-portal-wlr | 0.7.1 | ScreenCast and Screenshot only, through wlr-screencopy (Sash does not offer it) |
| xdg-desktop-portal-gnome / -kde | 48.0 / 6.3.5 | need their own compositors for capture |
| geoclue-2.0 | 2.7.2 | system service; agents allowed by a root-owned whitelist in /etc/geoclue/geoclue.conf |
| flatpak | 1.16.6 | `flatpak override`, `permissions`, `permission-show`, `permission-set`, `permission-remove`, `permission-reset` |
| packagekit | 1.3.1 (apt backend) | not on a minimal system, not on this host |
| unattended-upgrades | 2.12 | root timer, security updates |
| accountsservice | 23.13.9 | |
| systemd-coredump | 257.13 | apport is not in Debian |

PackageKit's polkit defaults in trixie (allow_active): `system-sources-refresh` yes,
`system-update` auth_admin_keep, `package-install` auth_admin_keep, `package-remove`
auth_admin, `trigger-offline-update` yes, `upgrade-system` auth_admin; Debian's
rules file gives group sudo `upgrade-system` and `trigger-offline-update` with no
prompt.

## 1. "What apps may use": Location, Camera, Microphone, Screen recording

How permissions work for a Flatpak app, and only for one:

- **The sandbox** (static, from the app's metadata, changed per user by `flatpak
  override --user`, stored in ~/.local/share/flatpak/overrides/<app>): `--socket=
  pulseaudio`, `--device=all` (every /dev node, webcams included), `--filesystem=`,
  `--talk-name=` and so on. Takes effect at the app's next start.
- **The portals** (dynamic, asked at run time): the app calls
  `org.freedesktop.portal.*` on the session bus; the frontend asks a backend's
  `impl.portal.Access` to show a consent dialog, and keeps the answer in the
  permission store. Strings found in the trixie frontend binary: `devices`, `camera`,
  `location`, `screencast`, `background`, `notifications`, `wallpaper`, `inhibit`,
  `usb`, `realtime`, `gamemode`, `microphone`. Which table and id each portal uses
  (proposed reading, from the portal's documentation: Camera in table `devices`, id
  `camera`; Location in `location`/`location`; `screencast` holding restore tokens)
  is listed under "Not verified". The store is readable and writable over D-Bus and
  through `flatpak permission-show/-set/-remove/-reset`.
- **Lockdown** (global, per user): the frontend and the gtk backend both carry the
  `org.freedesktop.impl.portal.Lockdown` keys `disable-camera`, `disable-location`,
  `disable-microphone` (also `disable-sound-output`, `disable-printing`,
  `disable-save-to-disk`, `disable-application-handlers`; read from both trixie
  binaries). The gtk backend takes them from GNOME's lockdown GSettings. A backend that
  sets one makes the frontend refuse that portal for every app.

| Row | Backend | What "N apps" can honestly mean | Holes |
|---|---|---|---|
| Location | the Location portal, which asks geoclue; table `location` | Flatpak apps with a `location` entry, allowed | geoclue's own per-app consent needs an **agent**, and agents are a root-owned whitelist (gnome-shell, Phosh, elementary…): Sash cannot be one without a file in /etc/geoclue/conf.d (packaging). The Wi-Fi source sends nearby access points to a web service; trixie's conf sets no URL (examples only). A non-sandboxed app talks to geoclue directly, past any portal switch. Lockdown's `disable-location` is a global Off for portal users |
| Camera | the Camera portal (PipeWire); table `devices`, id `camera` | Flatpak apps allowed in the table **plus** apps with `--device=all` (they open /dev/video* directly, the portal is never asked) | the consent dialog comes from the Access backend: today `gtk` (a GTK program, not first-party). Turning off `--device=all` also removes gamepads and other devices |
| Microphone | **no per-app gate**. The old Device portal (`devices`, `microphone`) is deprecated; apps record through `--socket=pulseaudio` (PipeWire's pulse server) with no question | Flatpak apps holding the pulseaudio socket | turning it off also kills their sound output. Native apps and any app holding the socket record freely; WirePlumber's own access rules are not consulted |
| Screen recording | the ScreenCast portal needs a backend that can capture; none fits Sash | **nothing**: no client can capture the screen today | needs one of the open options in docs/plan.md ("Screen sharing", A, B or C); until then a list of apps would be fiction. The `screencast` table holds restore tokens, not an allow/deny |

**Non-Flatpak apps cannot be restricted** by any of this: a program installed with apt
runs as the user and can open /dev/video*, the PipeWire socket and geoclue directly.
The page must say so in plain words ("Applies to apps from Software (Flatpak). Other
apps can use these without asking.").

**Portal backend.** Camera and Location work today through `xdg-desktop-portal` + the
`gtk` backend (its Access dialog), since sash-portals.conf already routes there. A
first-party `org.freedesktop.impl.portal.Access` in sash-shell (next to its Settings
backend) would give a Sash-styled consent dialog; ScreenCast would need the screen
sharing decision first. No xdg-desktop-portal-sash binary is needed: sash-shell already
owns `org.freedesktop.impl.portal.desktop.sash`.

**Trust.** The consent dialog is a trust surface (an app could draw a look-alike);
sash-shell's prompt as an overlay layer surface, like the polkit prompt, is the
answer, with the same known limit. App ids and names from the store are client text.
Writing the store from Settings is allowed (sash-settings may use D-Bus); Software
must not (it has no D-Bus) and uses `flatpak override --user` and
`flatpak permission-set` through `/usr/bin/flatpak` on its worker.

**Recommendation.**
- Rows for **Camera** and **Location**: counts read by Settings from the permission
  store (`Lookup` on `devices/camera` and `location/location`) plus, for Camera, the
  installed apps with `--device=all` (from Software's metadata reading, which then has
  to live where Settings can call it: see decision 2). The sub-page lists the apps,
  each with a switch for the portal permission and a button "Open in Software" for the
  sandbox (the approved plan: toggles on Software's app page).
- **Microphone**: the row lists apps with the pulseaudio socket and says "Can record
  and play sound"; the switch is on Software's app page and says it also stops their
  sound.
- **Global switches** (the mockup's Location "Off"): sash-shell, already the portal's
  Settings backend, also implements `impl.portal.Lockdown` and routes it to `sash` in
  sash-portals.conf; Settings' switches for Location, Camera and Microphone set
  `disable-location`, `-camera`, `-microphone`. That turns the **portals** off for every
  app; it cannot stop apps with `--device=all`, the pulseaudio socket or no sandbox, and
  the row's text says so. It needs keys on the closed list (asked, e.g.
  `privacy.location`, `privacy.camera`, `privacy.microphone`). geoclue itself stays
  root's to configure.
- **Screen recording**: shown as "Not available: Sash does not let apps record the
  screen yet" until the screen sharing option is chosen and built.
- Later, its own step: a Sash Access backend in sash-shell (consent dialog), replacing
  `gtk` for Access in sash-portals.conf.

**Size.** Counts and sub-pages: medium (Settings, D-Bus to the permission store,
stand-in store on a private bus in tests). Software's toggles: medium. Lockdown
backend: small (beside the Settings backend, tested with the real frontend on a
private bus as the Settings backend is). Access backend: medium. Screen recording: its own milestone (large).

## 2. Updates: "system and apps together"

**Apps (Flatpak).** Software already lists updates and runs them. "Discord — From the
App store" (the mockup says "App store"; the app is called Software). Settings either
links to Software's Updates, or runs the same code: sash-settings does not depend on
sash-software, so the code moves into sash-ui (as .desktop parsing did) or the
dependency is added (decision 2). Sizes per update come from `flatpak remote-ls
--updates --columns=download-size` (to check on 1.16).

**System (Debian).**

| Way | Count without root | Start without root | Notes |
|---|---|---|---|
| `apt list --upgradable` | yes, but only as fresh as the last root `apt update`; apt says its CLI is not stable | no | a plain trixie only refreshes the lists by apt-daily if APT::Periodic is set (unattended-upgrades does it); not verified |
| unattended-upgrades | — | runs as root on its own timer | security updates only by default; Sash could show "Automatic security updates: on" by reading /etc/apt/apt.conf.d (read-only) |
| PackageKit over D-Bus (zbus) | `GetUpdates` (no authorisation), `RefreshCache` (polkit yes) | `UpdatePackages`: `system-update` auth_admin_keep (a password through Sash's agent); download-only then `trigger-offline-update` (yes) and the update runs at the next restart | not installed on minimal trixie or this host; testable only on stand-in buses (VM runs are off). The mockup's "Needs a restart to finish" is exactly PackageKit's offline update |

CLAUDE.md says PackageKit (system packages) is "later, its own question". Using it is
a rule change for the owner, not a plan. It also runs packages' maintainer scripts as
root on the user's word, so the polkit agent has to be proven on a real polkitd first.

**Automatic updates** ("Look for updates every day", "Download, then ask") is
background network access by the shell or Settings: by the owner's pattern it needs a
switch that turns it off completely, and keys on the closed list (asked). "Restart to
finish: never while something is unsaved" needs every app to report unsaved state
(only the Text Editor knows it): not feasible.

**Recommendation, now.** The page shows:
1. **Apps**: the Flatpak updates with their count, Update and Update all, a "Check
   again", from Software's code (decision 2); the sidebar badge counts these.
2. **System**: "Updated by the system's package manager (apt)", plus, read-only, whether
   unattended-upgrades is on, and nothing else. No count.
3. No automatic-updates rows and no history until asked (the history would need a log
   Sash does not keep; Flatpak's is `flatpak history`, root's apt history is readable
   in /var/log/apt/history.log but holds every package name).
Later, if the owner opens the PackageKit question: the system row with a count, Update
(password through the agent) and the offline update.

**Size.** Apps part: small to medium (plus the code move). PackageKit: large, and its
own investigation of the agent on real polkitd.

## 3. "Send crash reports, anonymous, only after a crash"

What it would take: a panic hook (and for native crashes, systemd-coredump's dumps in
/var/lib/systemd/coredump, readable by the user for their own processes) that saves a
report; a page that asks to send it; an **endpoint** that receives it (a server Sash
does not have, with a privacy policy, retention and an operator); a format (minidump
crates such as minidumper/crash-handler are new dependencies). Sash has none of this.

Risks: a crash report is never anonymous in practice. A minidump holds stack and heap
memory: typed text, file names, passwords in the polkit and lock prompts, window titles
— exactly the client text the rules say is never logged or recorded. Even a backtrace
can carry the message of a panic that quotes user text (the reason the Text Editor's
hook prints only the location). Sending one is a network request with the IP address.

**Recommendation: leave it out.** Show no row (or the row as "Sash sends no crash
reports" with no switch, if the owner wants the mockup's line filled). What is worth
doing without a network: every binary gets the Text Editor's hook (location only,
never the message), so a crash leaves nothing personal in the journal. Size: small
(the hooks); the reporter itself: large and needs a server.

## 4. "Remember recently opened files"

Who writes `~/.local/share/recently-used.xbel`: GTK apps (GtkRecentManager) by
default; others vary (KDE keeps its own list; LibreOffice, Firefox and Flatpak apps
not checked here). **Not Sash**: no Sash app writes it. GTK honours the GSettings key `org.gnome.desktop.privacy
remember-recent-files` (and `recent-files-max-age`) read from dconf; whether GTK reads
it through the Settings portal inside a Flatpak is not verified, and Sash's Settings
backend answers only `org.freedesktop.appearance` today.

What Sash can honestly control:
- the launcher's Recent list and Files' Recent (read and shown, or not);
- the file itself: clear it (built, with Undo); or, while off, empty it again whenever
  it changes (an inotify watch in the shell), which removes what apps wrote but cannot
  stop them writing;
- its own apps (Files, Text Editor, Gallery), which write nothing today.

**Recommendation.** A key `privacy.recent_files` (asked; on by default). Off means: the
launcher and Files show no Recent section (sash-ui's reader returns nothing), the list is cleared
once (with Undo, as today) and Sash's own apps never add to it. The detail text says
the truth: "Other apps may still keep their own lists." The inotify "keep clearing"
behaviour is offered as an option, not proposed (it fights other apps). Writing the
GNOME key into dconf is not proposed (a second config system). Size: small.

## 5. "Account and sync" on the account card

There is no Sash account and nothing syncs; the label promises something that does
not exist. The card already opens the Users page, which is "not available" today.

**Recommendation.** The card shows the user's real name and picture from
AccountsService (as the greeter does) and the line "Your account" (the design's string
"Account and sync" is in docs/design.md, so changing it is the owner's decision), and
opens **Users**, whose first section is "You": name and picture (AccountsService
`SetRealName`, `SetIconFile`, "change own user data", usually no password; picture from
the existing gallery), password (`change-own-password` is auth_admin on the host,
through the agent). Other accounts later. Names are client text. Size: small for name
and picture (docs/settings-investigation.md), the password once the agent is proven.

## 6. "Lock when the computer goes to sleep"

CLAUDE.md (Session lock, owner): "It always locks before sleep", and sash-shell holds a
logind delay inhibitor for it. A switch that turns it off conflicts with that rule.

Options:
- **A. Shown fixed** (recommended): the row reads "Lock when the computer goes to
  sleep — Always" with no switch (or a switch shown on and disabled with a reason, if
  "no hidden controls" is read that way). No new key, no rule change, nothing weaker.
- B. A setting `power.lock_on_sleep` (asked): off skips the lock in both paths (the
  logind inhibitor for the lid and the launcher's Sleep, and the `power.sleep` idle
  path, where the shell locks before `systemctl suspend`). Whoever opens the lid then
  has the session. It changes an owner rule.

Size: A is tiny (one row); B small.

The mockup's line "Ask for the password to change settings like these" is out of this
report's scope; if it means system settings that need an administrator, polkit's
policy decides that (the agent always asks when told to), so it is not a Sash setting
either.

## Summary

| Row | Backend | Feasible now | Recommendation |
|---|---|---|---|
| Location | Location portal + geoclue; permission store `location`; Lockdown `disable-location` | counts and per-app switches for Flatpak apps; a global Off for portal users through a Lockdown backend in sash-shell | counts, sub-page, global switch (asked); say other apps are not limited |
| Camera | Camera portal (`devices/camera`) + `--device=all`; Lockdown `disable-camera` | yes for Flatpak apps (store over D-Bus in Settings; overrides in Software) | counts both kinds; switches on the sub-page and Software's app page; optional global switch |
| Microphone | `--socket=pulseaudio` (no portal gate) | list only; the switch also stops sound | list "can record and play sound"; switch on Software's app page |
| Screen recording | ScreenCast portal + a capture path Sash does not have | nothing can record | "Not available yet"; decide the screen-sharing option first |
| Updates: apps | Software's flatpak code | yes | on the Updates page, from code moved into sash-ui (or a link) |
| Updates: system | apt / unattended-upgrades read-only; PackageKit later | a status line only | keep "from the package manager" plus unattended-upgrades on/off; PackageKit is its own question |
| Automatic updates | a timer in the shell, network | yes, but new keys and network | not now (asked) |
| Crash reports | panic hook, coredump, a server | no endpoint | leave out; location-only panic hooks in every binary |
| Recent files | `recently-used.xbel` (written by apps) | the launcher, clearing, Sash's apps | `privacy.recent_files` (asked) with honest text |
| Account and sync | AccountsService | name, picture, password (agent) | card shows name and picture, opens Users; relabel (asked) |
| Lock on sleep | logind inhibitor in sash-shell | already always on | show fixed ("Always"), no setting |

## Decisions for the owner

1. App permissions: counts read by Settings from the permission store over D-Bus, the
   switches for overrides on Software's app page (via `/usr/bin/flatpak`), and the
   plain statement that non-Flatpak apps are not limited?
2. Software's flatpak code for Settings (updates, `--device=all` counts): move it into
   sash-ui, add a dependency from sash-settings on sash-software, or link to Software?
3. Global switches for Location, Camera and Microphone through a Lockdown backend in
   sash-shell (new keys), knowing they stop the portals only?
4. Screen recording: shown "Not available" until one of the screen-sharing options
   (docs/plan.md: A, B or C) is chosen?
5. A Sash Access backend (the consent dialog) in sash-shell, later, instead of `gtk`'s?
6. Updates: apps plus a read-only system line now; PackageKit stays a later question?
   Automatic update checks: not now?
7. Crash reports: left out, and location-only panic hooks in every binary?
8. `privacy.recent_files` as a new key, with the semantics above?
9. The account card: "Account and sync" relabelled (proposed "Your account"), and Users
   built with name, picture and password?
10. Lock on sleep: shown fixed, or a new key `power.lock_on_sleep`?
11. The mockup's "From the App store" reads "From Software"?

## Sources

- debian:trixie container (apt-cache policy, `apt-get download` and `dpkg -x`, no
  installs): package versions above; /usr/share/xdg-desktop-portal/portals/*.portal of
  gtk, wlr and gnome; table names found in /usr/libexec/xdg-desktop-portal; PackageKit's
  polkit policy and rules files; /etc/geoclue/geoclue.conf; flatpak's man pages.
- The repository: sash-settings/src/app.rs and app/system.rs, sash-software/src/flatpak.rs,
  sash-shell/data/sash-portals.conf, sash-shell/src/system/session.rs,
  sash-shell/src/polkit/, sash-ui/src/recent_files.rs, sash-text-editor/src/main.rs,
  docs/plan.md (portals, P1), docs/settings-investigation.md,
  docs/settings-pages-investigation.md, docs/app-store-investigation.md.
- The owner's mockups 42 and 43 (text only).

## Not verified

- The permission-store tables and ids per portal (`devices`/`camera`,
  `location`/`location`, what `screencast` holds), the store's D-Bus methods, and the
  Device portal's deprecation: from the portal's documentation as remembered, not read
  in this run (only the strings were seen in the binary). `flatpak permissions` on the
  host printed nothing (an empty store; the host is not trixie).
- How the trixie frontend applies `disable-microphone` (only the old Device portal asks
  for the microphone; the pulseaudio socket is not a portal).
- Whether download-only PackageKit updates need authorisation; whether trixie's
  apt-daily refreshes the lists without unattended-upgrades.
- geoclue 2.7.2's behaviour with no agent registered, and whether it has a compiled-in
  Wi-Fi locate URL (the conf sets none).
- Whether GTK inside a Flatpak reads `remember-recent-files` through the Settings portal.
- Whether WirePlumber in trixie applies any per-app recording rule to Flatpak apps.
- `flatpak remote-ls --updates` size columns on 1.16.
- Nothing here ran against a real portal, geoclue, PackageKit or polkitd; the host is
  Arch (not Debian) and was not used for these facts.
