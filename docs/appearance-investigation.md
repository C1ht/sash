# Other apps following the appearance (investigation, owner 2026-12-13)

Question: when the appearance changes (quick settings' Dark mode or Settings), how do
apps that are not Sash's own (Firefox, Chromium, GTK and Qt apps) follow it? No code
yet; this is the report. Claims marked **unverified** need a check before building.

## How apps ask today

- The standard question is the desktop portal's Settings interface,
  `org.freedesktop.portal.Settings`, namespace `org.freedesktop.appearance`:
  `color-scheme` (u: 0 no preference, 1 prefer dark, 2 prefer light), `accent-color`
  ((ddd), sRGB 0 to 1), `contrast` (u: 1 higher), `reduced-motion` (u: 1 reduced). Apps
  read it and listen to `SettingChanged`.
  ([frontend spec](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.portal.Settings.html))
- The portal (xdg-desktop-portal, trixie ships 1.20.x;
  [tracker](https://tracker.debian.org/pkg/xdg-desktop-portal)) asks a backend for the
  answer: a program on the session bus implementing
  `org.freedesktop.impl.portal.Settings`: `ReadAll(as) -> a{sa{sv}}`,
  `Read(s, s) -> v`, signal `SettingChanged(s, s, v)`
  ([backend spec](https://flatpak.github.io/xdg-desktop-portal/docs/doc-org.freedesktop.impl.portal.Settings.html)).
- Which backend: `/usr/share/xdg-desktop-portal/portals/NAME.portal` (DBusName,
  Interfaces) and `sash-portals.conf` with `[preferred]`, chosen by
  `XDG_CURRENT_DESKTOP` (sash-wm sets "Sash")
  ([portals.conf](https://flatpak.github.io/xdg-desktop-portal/docs/portals.conf.html),
  [writing a backend](https://flatpak.github.io/xdg-desktop-portal/docs/writing-a-new-backend.html)).
  Today there is no sash-portals.conf, so a Sash session falls back to whatever
  portals.conf the distribution has; on this machine gtk's backend, which answers
  from GNOME's settings, not Sash's.

## Who reads what

| App kind | Follows | Source |
|---|---|---|
| Firefox | the portal's color-scheme (since bug 1734934; from 141, 0 means light) | [bug 1734934](https://bugzilla.mozilla.org/show_bug.cgi?id=1734934) |
| Qt 6 (GTK 3 platform theme) | the portal's color-scheme (1 = dark) | [qgtk3portalinterface.cpp](https://codebrowser.dev/qt6/qtbase/src/plugins/platformthemes/gtk3/qgtk3portalinterface.cpp.html) |
| GTK 4 / libadwaita | the portal's color-scheme (**unverified**: the GTK version) | [KDE bug 511083](https://bugs.kde.org/show_bug.cgi?id=511083) |
| GTK 3 | a dark theme name (Adwaita-dark) or prefer-dark from GNOME's settings, not color-scheme (**unverified**) | none found |
| Chromium | **unverified** (not found) | none |

## Options

- **A. The shell answers the portal (recommended).** sash-shell owns
  `org.freedesktop.impl.portal.desktop.sash` on the session bus through the zbus it
  already uses, implements the Settings backend from the appearance and accent it
  already reads from sash-wm, and sends SettingChanged when they change. Files to
  install: `sash.portal` (Interfaces: Settings) and `sash-portals.conf` (Settings from
  sash, the rest from gtk, so file choosers and the like keep working). For: Firefox,
  Qt 6 and GTK 4 follow at once, with no write to the user's configuration and no
  new crate; the accent can follow too. Against: needs the xdg-desktop-portal package
  (and xdg-desktop-portal-gtk for the other portals); the portal expects a backend it
  can start through D-Bus activation, but sash-wm starts the shell, so an app that
  asks before the shell is up gets no answer (**unverified**: how the portal behaves
  then); a D-Bus name the tests must keep off the owner's session bus, as the
  notification server does.
- **B. Write GNOME's settings** (`org.gnome.desktop.interface color-scheme` and
  `gtk-theme`) through dconf, so gtk's portal backend and GTK 3 apps read them. For:
  covers GTK 3 (the theme name). Against: writes the user's GNOME configuration (also
  read by GNOME if they use it), needs dconf, and depends on gtk's backend.
- **C. Environment variables at app start** (GTK_THEME=Adwaita:dark). For: GTK 3
  without dconf. Against: fixed when the app starts, no live switching, wrong after a
  change; not recommended.

A covers most apps live. GTK 3 apps stay light until B is added as well (it can come
later on its own).

## Built (owner, 2026-12-13)

Option A is built (docs/plan.md). Found while testing with the real portal: with
XDG_DESKTOP_PORTAL_DIR set, the portal reads `sash-portals.conf` from that directory;
it logs "Preferred portals for interface 'org.freedesktop.impl.portal.Settings': sash,
gtk" and "Using sash.portal for org.freedesktop.impl.portal.Settings (config)"; a
backend that comes up after the portal is still used (no D-Bus activation file
needed when the shell is running).

## Qt and KDE apps (measured, 2026-12-13)

On the development host (Qt 6.12.1, Dolphin 26.12, KF 6.32): no Breeze style, no
plasma-integration and no colour schemes in /usr/share/color-schemes are installed,
so Dolphin draws with Qt's Fusion style and whatever palette the Qt platform theme
gives; there is no KDE colour scheme to switch (writing kdeglobals would need a scheme
to name, and KDE apps outside Plasma only read it).

A Qt 6 probe (offscreen, Fusion) against a stand-in portal on a private bus:

| QT_QPA_PLATFORMTHEME | portal dark (1) | portal light (2) |
|---|---|---|
| unset (what the dock gives apps today; XDG_CURRENT_DESKTOP=Sash) | light (#efefef) | light |
| xdgdesktopportal | dark (#323232, text #f0f0f0) | light |

A SettingChanged while running updates Qt's colour scheme but not the Fusion palette:
an app follows the setting when it starts, not live (Dolphin itself not measured).
gtk3 needs an X or GTK display and was not measured offscreen.

Built (owner, 2026-12-13): apps the dock, the launcher and Files start get
QT_QPA_PLATFORMTHEME=xdgdesktopportal unless the session sets one (docs/plan.md).

## What A would need from the owner

- A rule exception: sash-shell owns a second D-Bus name (it already owns the
  notification name).
- The installed files (sash.portal, sash-portals.conf), noted for when packaging
  resumes, and the dev runs' setup.
- Tests: a ReadAll and a SettingChanged through a private test bus, never the session
  bus.
