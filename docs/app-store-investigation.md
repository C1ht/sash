<!-- SPDX-License-Identifier: Apache-2.0 -->
# App store: investigation (2026-12-14)

The owner sent mockup 16, "App store (Discover and app page)", and asked for the app
store. CLAUDE.md: a new area is investigated and reported first; a new crate and its
name need the owner's approval. Nothing is built. The mockup is not copied into the
repository (its wallpaper and the app icons in it are not ours; the page loads fonts
from the web); its values go into docs/design.md when the work starts.

## The owner's answers (2026-12-14)

1. "Software": the crate and binary `sash-software`.
2. Yes: started by sash-wm like Files, with Sash's bar.
3. "Always have Flatpak support": user installations, and the store makes sure the
   user has Flathub (added for the user when missing).
4. No network besides flatpak's own.
5. Yes: roxmltree and flate2 as direct dependencies.
6. Left to Claude: Flatpak apps' icons and .desktop files are found in both export
   trees (system and the user's own), with the existing caps (CLAUDE.md, "Software").
7. An install keeps running when the window closes.

The steps are renamed W1 and W2 (CLAUDE.md, "Software").

## What the mockup shows

Two windows of 1500 x 1000, the same app in two states, dark theme only, on the glass
of the other panels (#15191C at 82%, blur 55, radius 13).

- **Top row, 55 high**, hairline #2B3238 below: the window buttons drawn by the app
  (as in the Files mockup), back and forward (34 x 34, white 8%, radius 8), a search
  field in the middle (420 wide, 34 high, white 8%, "Search apps and games" at 62%),
  an "Updates" button with an accent count badge (19 high, #5EC4BE, text #0B1F1E
  13/600), and an account disc (34, accent 22%, initials "AK").
- **Sidebar, 233 wide**, as in Files: Discover (selected, white 12%), Updates (2),
  Installed (48); "Categories": Create, Work, Games, Develop, Internet, Audio and video,
  Utilities; at the bottom "Sources": Flathub, System packages (plain text, 62%).
- **Discover** (content #1D2226, padding 29 34, at most 1226 wide):
  - A featured banner 280 high, radius 21, a gradient (#16233F, #243F6B, #C8672E) with
    rings, the app's icon at 144 with a drop shadow, "Featured this week" (13/600,
    #FFC08A), the name 34/600, the summary 17 at 78%, "Install" (44 high, radius 22,
    white, text #16233F 17/600) and "See details" (white 16%), four page dots.
  - "Editors' picks" (17/600) with "See all" (accent): four cards (#22282C, 1 px
    #2B3238, radius 13, padding 16): icon 55, name 17/600, category 13 at 62%, the
    summary on two lines, a star rating (13, star #E8B04B), and a pill button 29 high:
    Install (accent fill), Open (white 8%) or Update (accent 20%, accent text).
  - "Popular this week" with "Top charts": two columns of numbered rows 55 high (rank
    17/600 at 58%, icon 44, name 13/600, category, rating, the pill button).
- **App page**: icon 89, name 34/600, developer 17 at 62%, chips 25 high ("Verified"
  in the accent, the category, "Free and open source"), Install (44 high, accent) with
  "Sample size, no in-app purchases" under it; a row of four facts divided by
  hairlines (Rating 4.6, Licence GPL-3.0 "open source", Source Flathub "sandboxed",
  Works offline Yes "no account needed"; values 21/600); three screenshots 390 x 244,
  radius 13; "About" (17 at 62%, line 1.6); "Permissions" as chips (Files: your home
  folder, Network: none, Devices: graphics tablets); a Ratings card 320 wide (the
  average 34/600, five stars, a 5..1 histogram with bars 5 high in #E8B04B,
  "Write a review").
- The mockup itself marks the ratings "sample data".

## What it needs underneath

Researched on trixie (a `debian:trixie` container) and the host; sources in the notes.

| | Flatpak | System packages (PackageKit) |
|---|---|---|
| trixie | flatpak 1.16.6, not installed on a minimal system | packagekit 1.3.1 (apt backend), not installed on a minimal system |
| Driven by | the `flatpak` CLI with `--columns=` (no `--json` in 1.16), or libflatpak (C/GObject; Rust `libflatpak` 0.7 pulls in glib) | D-Bus `org.freedesktop.PackageKit` through the zbus we have: transactions, `Percentage`, signals, `Cancel` |
| polkit | `--user` installs need none. System: install and uninstall auth_admin_keep, but Debian's rules let group sudo install, uninstall and change remotes **with no prompt** | install auth_admin_keep, remove auth_admin |
| Catalogue | AppStream XML per remote (`/var/lib/flatpak/appstream/<remote>/<arch>/active/appstream.xml.gz`, icons 64 and 128 beside it), refreshed by `flatpak update --appstream` | DEP-11 YAML from apt (no YAML crate in the tree) |
| Flathub | not configured by default; `flatpak remote-add` (user: no polkit) | — |
| On this host | flatpak 1.18.6 with a system flathub remote | not installed: testable only in the VM |

- **Parsing:** roxmltree (already in the tree through resvg) and flate2 (through png)
  would read the catalogue, with size and node caps; no new crate enters Cargo.lock,
  but both become direct dependencies (approval). The Rust `appstream` crate is stale
  and brings new crates.
- **Permissions before install:** `flatpak remote-info --show-metadata` prints the
  app's sandbox (`[Context]`: shared, sockets, devices, filesystems) from the local
  summary cache. "Works offline" follows from no `network` in `shared`.
- **Installs and updates** run for minutes. The CLI prints progress for a terminal
  (brittle to parse; cancel by stopping the PID we started); updates by
  `flatpak remote-ls --updates`.
- **Featured, picks, popular, top charts, install counts** come only from Flathub's
  web API (`/collection/popular`, `/app-picks/...`, `/stats/...`). **Ratings and
  reviews** come from ODRS (odrs.gnome.org), whose privacy page says it logs the IP
  address and keeps a user hash, distro and locale with each review.
- **Screenshots** are remote images (a network fetch per app page).

## What it means for Sash

- **Installed apps in the launcher and dock:** sash-ui finds .desktop files in
  `$XDG_DATA_DIRS`; Flatpak's export directories are in it only if the session sets
  them (trixie does it in /etc/profile.d and a systemd environment generator; whether
  Sash's session start runs either is not verified).
- **Icons:** the icon loader reads /usr/share/icons and /usr/share/pixmaps only
  (CLAUDE.md, E3), so every Flatpak app (exports/share/icons) and every catalogue icon
  shows the fallback. Fixing it needs a rule change (e.g. also the root-owned
  /var/lib/flatpak/exports/share/icons and the system catalogue's icons; user installs
  would stay at the fallback).
- **Trust:** everything in a listing (name, summary, description, developer, release
  notes) is client text: sash-text's untrusted type, capped, never logged; the
  description's markup shown as plain paragraphs; links shown, never followed by
  themselves. The store never offers "add any remote", bundles or untrusted packages.
  flatpak checks the remote's signatures. The app needs no privileged Wayland role
  beyond what Files has; opening an installed app uses the activation-token rule.
- **The account disc** in the mockup has nothing behind it (no accounts in Sash).

## Proposal

1. **A new crate and app:** `sash-store`, binary `sash-store`, shown as "App store"
   (or "Software", the plain name other desktops use). Started by sash-wm like Files,
   with the same small role (read the settings, ask for blur). The top row: Sash's
   server-side bar, as for Files (option A); search, Updates and the sidebar inside.
2. **Step A1, Flatpak from Flathub, offline catalogue:** user installations (`--user`:
   no polkit, nothing system-wide changes), the `flatpak` CLI on a worker thread (no
   new crates); Flathub added for the user on first use, after asking. The catalogue
   from the local AppStream file (roxmltree + flate2, capped). Discover without the web:
   the banner and the cards from "recently updated" in the catalogue (no "Featured",
   no "Editors' picks", no rank numbers); Categories; search; the app page (developer,
   licence, the sandbox's permissions as chips, "Works offline", About, Install, Open,
   Remove, progress, Cancel); Installed; Updates with the count. No ratings, no reviews,
   no screenshots, no account disc. Cards in the mockup's style.
3. **Step A2, if wanted:** the icon rule change and XDG_DATA_DIRS for Flatpak (so
   installed apps show in the launcher with their icons).
4. **Later, each its own question:** system installations (and the silent installs
   for group sudo), system packages through PackageKit (not on minimal trixie, YAML),
   and anything on the web (Flathub's collections and app picks, screenshots, ODRS
   ratings; reviews and "Write a review" not proposed at all).

## Decisions for the owner

1. The name: `sash-store` shown as "App store", or "Software"?
2. Started by sash-wm like Files, with Sash's bar (option A)?
3. User installations only in A1 (no password, per user), and the store adds Flathub
   for the user after asking?
4. No network beyond flatpak's own in A1 (so no Featured, Editors' picks, Top charts,
   ratings, reviews or screenshots: the mockup's layout with offline data)? Or which
   web data you want (each sends your IP address to Flathub or GNOME).
5. roxmltree and flate2 as direct dependencies (already in the tree)?
6. A2: the icon loader may read Flatpak's root-owned export icons, and the session
   makes sure XDG_DATA_DIRS includes Flatpak's exports?
7. An install keeps running when the window closes (the worker finishes it), or Close
   asks first?

Sources: Debian trixie packages flatpak 1.16.6-1~deb13u4, packagekit 1.3.1-1+deb13u1,
appstream 1.0.5 (apt-cache show, and the polkit policy and rules files from the
packages, in a debian:trixie container); the Flathub API (flathub.org/api/v2/openapi.json);
ODRS (odrs.gnome.org, its privacy page, one ratings call); crates.io for libflatpak and
appstream; sash-ui/src/desktop/scan.rs and sash-ui/src/icon/loader.rs. Not verified:
Flathub's verification key in AppStream `<custom>`, /var/lib/swcatalog on trixie, the
ODRS submit fields, Flathub's API terms, Sash's session XDG_DATA_DIRS.
