# A GTK theme that matches Sash (investigation, 2026-12-17)

> As built (2026-12-17): the probe reversed two claims below. GTK 4.24 reads GSettings
> unless GDK_DEBUG=portals is set, and GTK 4.18 (trixie) reads the portal with or
> without it. Sash sets both variables for the apps it starts, so the plan holds; the
> findings are in docs/plan.md, "GTK theme (owner, 2026-12-17), as built".

The owner asked: "can you also make a gtk theme so the bars and stuff match sash?"
This is a new area, so this document is only a report. Nothing is built.
Facts marked **unverified** need a check (step 1 below) before anything is built.
The two GTK sets this report checks:

- **Host (Arch):** gtk3 3.24.52, gtk4 4.24.2, libadwaita 1.10.0 and
  xdg-desktop-portal 1.22.1.
- **trixie:** gtk3 3.24.49, gtk4 4.18.6, libadwaita 1.7.6 and
  xdg-desktop-portal 1.20.3. These were read from the .debs (`apt-get download` in a
  throwaway debian:trixie container), not installed.

No GUI app was started.

## 0. What GTK windows get on Sash today

| Fact | Evidence |
|---|---|
| GTK 3 and GTK 4 never bind `zxdg_decoration_manager_v1`. The only server-decoration protocol they know is KDE's `org_kde_kwin_server_decoration_manager`. | `strings` of libgdk-3 and libgtk-4, host and trixie: only `org_kde_kwin_server_decoration*`. In GTK source, `gdk_wayland_display_prefers_ssd()` is true only when that KDE manager exists and its default mode is Server ([gdkdisplay-wayland.c](https://github.com/GNOME/gtk/blob/main/gdk/wayland/gdkdisplay-wayland.c)). |
| sash-wm does not offer the KDE protocol. | `grep kde_kwin sash-wm/src`: no match. |
| So **every GTK window on Sash draws its own header bar or title bar (CSD)**. sash-wm treats it as a client that did not negotiate: no Sash bar, square, the 1 px outline (M11b), and no rounding. | sash-wm/src/layout/monitor.rs `shape()` returns `None` when `!server_side`. |
| Qt apps negotiate xdg-decoration. They already get Sash's bar. | docs/appearance-investigation.md; CLAUDE.md M11b |

The installed apps, from the libraries each binary in /usr/bin links against
(names only):

| Toolkit | Apps |
|---|---|
| GTK 3 | pinentry-gtk, zbarcam-gtk, canberra-gtk-play, claude-desktop. Firefox also uses GTK 3 (from /usr/lib/firefox). |
| GTK 4 (plain) | gssdp-device-sniffer, gtk4 tools |
| libadwaita | gthumb, zenity, cordial |

## 1. What a theme can reach

| Kind | Takes a named theme? | How the name is chosen | Dark / light | Accent |
|---|---|---|---|---|
| GTK 3 | Yes. It reads `$XDG_DATA_DIRS/themes/NAME/gtk-3.0/gtk.css`, and `gtk-dark.css` when dark is preferred. | **Not sandboxed:** GSettings `org.gnome.desktop.interface gtk-theme` (dconf, shared with GNOME). **Flatpak, or `GTK_USE_PORTAL=1`:** the portal's `org.gnome.*`. `GTK_THEME=Name[:dark]` overrides both. ([gdkscreen-wayland.c 3.24](https://github.com/GNOME/gtk/blob/gtk-3-24/gdk/wayland/gdkscreen-wayland.c), [gdk.c `gdk_should_use_portal`](https://github.com/GNOME/gtk/blob/gtk-3-24/gdk/gdk.c)) | Only through the theme name (`Sash` or `Sash-dark`). It never reads `org.freedesktop.appearance` `color-scheme`. | No input. The theme must carry the accent. |
| GTK 4 4.24 (host) | Yes (`gtk-4.0/gtk.css`). Themes may use `@media (prefers-color-scheme)`. | **Only the portal** when xdg-desktop-portal is on the bus: `ReadAll` of `org.gnome.*` and `org.freedesktop.appearance`. No GSettings. ([gdksettings-wayland.c](https://github.com/GNOME/gtk/blob/main/gdk/wayland/gdksettings-wayland.c), [gdk.c `gdk_display_should_use_portal`](https://github.com/GNOME/gtk/blob/main/gdk/gdk.c)) | Portal `color-scheme` maps to `gtk-interface-color-scheme`. | Portal `accent-color` maps to `gtk-accent-color`. |
| GTK 4 4.18 (trixie) | Yes | As GTK 3: GSettings, unless sandboxed or `GDK_DEBUG=portals` (the string "Failed to use Settings portal; falling back to gsettings" is present, and so is "Force use of portals"). Whether that debug flag works in Debian's release build is **unverified**. | Theme name or `gtk-dark.css`. No `prefers-color-scheme` media query (no such string in 4.18). | None |
| libadwaita (1.7 and 1.10) | **No.** It sets `gtk-theme-name` to `Adwaita-empty` and loads its own stylesheet at THEME priority. If `GTK_THEME` is set at all, it skips its stylesheet entirely, and the app is then styled by a theme written for plain GTK (it looks broken). ([adw-style-manager.c](https://github.com/GNOME/libadwaita/blob/main/src/adw-style-manager.c); the string "Adwaita-empty" is in both builds) | `~/.config/gtk-4.0/gtk.css` only. GTK 4 loads it at USER priority, above libadwaita. | Portal `color-scheme` (Sash already answers it) | Portal `accent-color`, read since 1.6. It is **rounded to the nearest of Adwaita's 9 presets** (`adw_accent_color_nearest_from_rgba`, present in 1.7 and 1.10; [adw-settings-impl-portal.c](https://github.com/GNOME/libadwaita/blob/main/src/adw-settings-impl-portal.c)). Sash's teal #5EC4BE becomes Adwaita's teal #2190a4, not ours. |

The portal already does part of this:

- sash-shell's Settings backend already sends `org.freedesktop.appearance`
  `accent-color` (sash-shell/src/portal.rs).
- For `org.gnome.*` it answers NotFound today.
- xdg-desktop-portal 1.20 merges its backends: the first configured backend wins
  `Read` and `ReadAll`, and `SettingChanged` from every backend is passed on
  ([settings.c 1.20.0](https://github.com/flatpak/xdg-desktop-portal/blob/1.20.0/src/settings.c)).
- `sash-portals.conf` already lists sash before gtk.
- So **sash-shell can also answer these, live, with nothing written to the user's
  home:**
  - `org.gnome.desktop.interface` `gtk-theme`
  - `org.gnome.desktop.interface` `font-name`
  - `org.gnome.desktop.wm.preferences` `button-layout`, which GTK turns into
    `gtk-decoration-layout`
- Every other `org.gnome.*` key still comes from the gtk backend (the user's dconf).

`settings.ini` does not help:

- `~/.config/gtk-3.0/settings.ini` and a theme's own `settings.ini` are read at
  GtkSettings' DEFAULT source.
- Values from the backend (GSettings or the portal) are read at a higher source and
  win. GSettings always reports a value (dconf's default "Adwaita"), so a
  `gtk-theme-name` in settings.ini is overridden.
- This comes from reading GTK 3's gtksettings.c and needs confirming in step 1
  (**unverified**).
- `gtk-decoration-layout` (buttons on the left) is a setting, not CSS. **A theme
  alone cannot move the buttons.** It has to come from the settings route.

## 2. Header bars: CSS look-alike, or Sash's own bar

### A. Make GTK's header bar look like Sash's (CSS)

| Sash's bar | GTK 3 / GTK 4 CSS | Feasible |
|---|---|---|
| 34 px high | `headerbar { min-height: 34px; padding: 0 }`, with the title buttons sized to fit | Yes. A header bar holding app widgets (entries, menu buttons) grows to fit them. |
| Bar tone: focused #15191C, unfocused #1B2024 (light: #E5E9EC, #EEF1F3) | `headerbar` and `headerbar:backdrop` (GTK 3: `.titlebar:backdrop`) | Yes |
| close, maximize, minimize on the left | `gtk-decoration-layout` = `close,maximize,minimize:`, a setting (section 1), not CSS | Through the portal or GSettings only |
| A 34 x 34 hit area, with a 21 px hover square of radius 5 behind a 15 px glyph; close turns #FF453A | `button.titlebutton { min-width/height 34; padding 0; background: none }` and `button.titlebutton:hover image { padding 3px; border-radius 5px; background-color: … }`. The `image` node is 15 + 2 x 3 = 21. | Yes, and clean |
| Sash's glyphs (2 px strokes) | `-gtk-icon-source: -gtk-recolor(url("assets/close.svg"))` in both GTK versions, otherwise the icon theme's `window-close-symbolic` | Yes. The SVGs are generated from the same shapes. |
| Title Manrope 13, weight 500 focused and 400 not, centred | `headerbar .title` (GTK 3) and `windowtitle .title` (GTK 4) | Yes, **if Manrope is installed for fontconfig**. Today it is only embedded in sash-text (`fc-list` finds no Manrope). |
| Window radius 13 and the 1 px outline (white 14% or 8%; light black 18% or 10%) | `decoration { border-radius: 13px; box-shadow: 0 0 0 1px … }` and `headerbar` top corners 13 | Partly. GTK draws its own rounded frame, but sash-wm draws a **square** 1 px outline around a CSD window (see section 0), so the corners will not line up. That is a sash-wm question, not CSS. |
| Inactive dim (black 14% or 4%) | sash-wm draws it over the client area. On a CSD window that area includes GTK's header bar, which Sash never dims on its own bar. | No. This is a sash-wm rule question. |
| No bar on tiled windows | GTK's header bar holds app content, so it cannot be removed | No (inherent) |

libadwaita apps are reachable only through `~/.config/gtk-4.0/gtk.css`, at USER
priority:

- The same rules work on `headerbar` and `windowcontrols > button`.
- The app's own colours stay Adwaita's, apart from the accent, which is rounded.

### B. Have GTK use Sash's server-side bar

- sash-wm would offer `org_kde_kwin_server_decoration_manager` with default mode
  Server. Smithay 0.7.0 ships it (`smithay::wayland::shell::kde::decoration`,
  `KdeDecorationState::new(display, DefaultMode)`).
- GTK 3 and GTK 4 windows **without** a custom title bar would then get Sash's real
  bar: rounded, dimmed, and identical by construction.
- Limit: GTK uses CSD whenever an app sets its own title bar
  (`gtk_window_set_titlebar`). That covers most GTK 4 apps and **every libadwaita
  app**. B covers older GTK 3 apps, dialogs and simple tools (pinentry-gtk) only.
- It is a new protocol global in sash-wm, so it needs the owner's approval. It would
  be unprivileged, version 1, and answer Server.

**Recommendation:** both, in this order:

1. B, a small sash-wm change. It gives the exact bar wherever GTK allows it.
2. A (the theme) for the header bars that remain.
3. Separately, the owner decides whether sash-wm should round and outline CSD
   windows (see the questions at the end).

## 3. Generating the theme so no colour literal leaves sash-theme

The generator:

- A pure function in sash-theme, `gtk_css(mode, accent) -> String`, that only
  formats strings. sash-theme keeps no dependencies.
- A small test-only writer (like docs/keybinds.md) writes the theme files into
  `data/gtk/`.
- A test regenerates them and fails if the committed files differ.

Where the values come from:

- **Colours:** only from `Theme::with_accent(mode, accent)`.
- **Template:** a CSS template with named placeholders (`{chrome}`, `{unfocused_bar}`,
  `{outline_focused}` …), kept beside the generator. A test fails if the template
  holds a colour literal (`#…`, `rgb(`, `rgba(`).
- **Metrics** (34, 21, 5, 15, 13): the template reads them as placeholders too.
  - Today they are sash-wm's `layout::decor` constants, which sash-theme cannot see.
  - Proposal: move the bar metrics into sash-theme (a `Bar` struct), and have sash-wm
    take them from there, as it does for colours.
  - The existing token test that reads docs/design.md is extended to these
    metrics.

What gets installed:

| Theme | Contents |
|---|---|
| `Sash` (light) and `Sash-dark`, each holding `gtk-3.0/gtk.css` and `gtk-4.0/gtk.css` | `@import` of GTK's built-in base (GTK 3: `resource:///org/gtk/libgtk/theme/Adwaita/gtk-contained[-dark].css`; GTK 4: `resource:///org/gtk/libgtk/theme/Default/Default-{light,dark}.css`; both paths are in the host and trixie libraries), then Sash's overrides: the header bar, title buttons, decoration, the accent on selection, focus and switches. |
| The accent | GTK 3 has no accent input. **Proposal:** one theme pair per preset (`Sash-teal`, `Sash-teal-dark`, … 16 directories). Each holds a few `@define-color` lines and an `@import` of one shared generated file, so the bulk is not repeated. The portal answers the matching name. |
| `Sash-common/assets/*.svg` | Glyph SVGs (close, maximize, restore, minimize) generated from sash-wm's glyph shapes |
| The user CSS for libadwaita (optional, see below) | The same header-bar rules as A, with colours for the current mode |

`tools/install-sash.sh` would install `/usr/share/themes/Sash*` and Manrope with its
OFL in `/usr/share/fonts/` (packaging is paused). Flatpak apps cannot see
/usr/share/themes: they would need an `org.gtk.Gtk3theme.Sash*` Flatpak extension,
which is out of scope.

### How the theme is chosen and kept in step

| Option | GTK 3 | GTK 4 (4.24) | GTK 4 (4.18) | libadwaita | Live | Writes the user's home |
|---|---|---|---|---|---|---|
| **P. The portal answers `gtk-theme`, `font-name` and `button-layout`, plus `GTK_USE_PORTAL=1` and `GDK_DEBUG=portals` in `sash_ui::apps` for the apps Sash starts** | yes, for apps Sash starts | yes, for every app in the session | yes, for apps Sash starts (**unverified** that the flag works) | button layout only | yes (SettingChanged) | no |
| G. Write GNOME's dconf keys (`gtk-theme`, `button-layout`) | yes, all apps | no (4.24 uses only the portal) | yes | button layout only | yes | yes (dconf, shared with GNOME sessions) |
| E. `GTK_THEME=Sash-teal:dark` at launch | yes | yes | yes | **breaks them** (it turns off libadwaita's stylesheet) | no | no |
| U. Write `~/.config/gtk-4.0/gtk.css` (and gtk-3.0) | (gtk-3.0/gtk.css: yes) | yes | yes | **the only route for header bars** | GTK 4 re-reads the file when it changes (**unverified**) | yes |

The limits of P:

- GTK 3 and GTK 4.18 apps started some other way (a terminal, another launcher) read
  GSettings instead. They stay Adwaita and keep their buttons on the right.
- The two variables also send these apps' file choosers through the portal (the gtk
  backend, which is already configured). That is acceptable, and the same as Flatpak.
- With P, a GNOME session that uses the same portal is untouched, because
  sash-portals.conf applies only when `XDG_CURRENT_DESKTOP=Sash`.

**Recommendation:**

- Use P. It needs no new setting: it follows the existing appearance and accent.
- Never set `GTK_THEME`.
- G and U write the user's configuration. That is the owner's call. U is the only way
  to restyle libadwaita header bars, and it would overwrite a file the user may own,
  so we would need to own a marked block, or refuse when the file is not ours.

## 4. Qt

- Qt apps negotiate xdg-decoration, so **their bars already are Sash's bars**.
- Their widgets get light or dark through `QT_QPA_PLATFORMTHEME=xdgdesktopportal`
  (built), but with the Fusion palette, not Sash's colours, and only when the app
  starts.
- A full Sash palette for Qt would need a qt6ct or KDE colour-scheme file in the
  user's home (kdeglobals), or a Qt platform-theme plugin (C++, a new component).
- Recommendation: nothing for Qt now. Whether Qt 6's portal theme uses `accent-color`
  is **unverified**, and can be checked with the existing Qt probe later.

## 5. Licensing

- Write the CSS from scratch: Apache-2.0, SPDX header in a CSS comment.
- `@import` GTK's built-in Adwaita or Default at run time, and write only overrides.
- Nothing from Adwaita's SCSS (LGPL-2.1+) is copied or translated, so no LGPL text
  enters the repo.
- Basing the theme on a copy of Adwaita's sources would make the theme LGPL and is not
  recommended.
- A self-contained theme with no `@import` is possible later, but it would mean
  styling every GTK widget ourselves: several thousand lines, and it must keep pace
  with GTK.

## 6. Size, steps, risks

The work is about 600 to 900 lines in all: the CSS template (~300 to 500 lines, both
GTK versions), the generator and its tests (~200), the KDE decoration in sash-wm
(~150 with tests), and the portal keys (~80). Each step ends with a report and a
STOP.

1. **Probe** (no theme yet). Run headless GTK 3 and GTK 4 test programs against a
   stand-in portal on a private bus, with throwaway `XDG_CONFIG_HOME` and
   `XDG_DATA_HOME` in the scratchpad, never the owner's session bus. Confirm:
   - the settings-source order (settings.ini against GSettings);
   - that `GTK_USE_PORTAL=1` (3.24) and `GDK_DEBUG=portals` (4.18, in the trixie
     container) make GTK read `gtk-theme` and `button-layout` from the portal, and
     that SettingChanged applies them live;
   - that a theme in a scratch `XDG_DATA_DIRS` loads.

   Tests: the probe programs themselves.
2. **sash-wm: `org_kde_kwin_server_decoration_manager`** (if approved). Tests:
   - a test client asking for client and for server mode gets the same bar as
     xdg-decoration;
   - the mode is recorded the same way;
   - a client that sets its own title bar keeps CSD.
3. **The generator and the theme files.** Tests:
   - the committed files are up to date;
   - the template has no colour literal;
   - every token used comes from `Theme`;
   - the metrics agree with docs/design.md;
   - the generated CSS parses (GTK's `gtk-builder-tool` is no help here; a
     headless GTK test program loads the theme and reports parse errors);
   - an offscreen render of a header bar at dark and light, compared with sash-wm's
     bar golden by eye.
4. **The portal keys and the launch variables.** Tests:
   - `Read` and `ReadAll(org.gnome.*)` give the theme name for each appearance and
     accent, plus `button-layout` and `font-name`;
   - one SettingChanged per change;
   - `sash_ui::apps` adds both variables unless the session already sets them;
   - the real xdg-desktop-portal on a private bus merges sash before gtk.
5. Optional, only if the owner says yes: the libadwaita user CSS (U).

Risks:

- GTK changes its CSS node names or settings plumbing (4.18 to 4.24 already moved
  settings from GSettings to portal-only).
- Apps with their own CSS at APPLICATION priority beat a theme.
- Header bars with large widgets stay taller than 34 px.
- The theme's rounded corners and sash-wm's square outline will not match until
  sash-wm decides about CSD windows.
- libadwaita's accent is never exact.
- Manrope has to be installed system-wide.
- A theme name the portal answers but that is not installed falls back to Adwaita
  silently.

## Questions for the owner

1. **Names:** may the themes be called `Sash`, `Sash-dark` and `Sash-<accent>[-dark]`?
   These are new names, and CLAUDE.md lists the allowed ones.
2. **sash-wm:** may it offer KDE's `org_kde_kwin_server_decoration_manager` (Server
   mode), so plain GTK windows get Sash's real bar?
3. **CSD windows in sash-wm:** should sash-wm round and outline client-decorated
   windows with radius 13 like its own (today they are square)? Should the inactive
   dim skip their header bar? sash-wm cannot tell where that bar ends.
4. **The portal:** may sash-shell's Settings backend also answer
   `org.gnome.desktop.interface` `gtk-theme` and `font-name`, and
   `org.gnome.desktop.wm.preferences` `button-layout`? This is a new set of keys and
   no new setting.
5. **Launch environment:** may `sash_ui::apps` add `GTK_USE_PORTAL=1` and
   `GDK_DEBUG=portals` for the apps Sash starts? Their file choosers then go through
   the portal.
6. **The user's home:** may Sash write `~/.config/gtk-4.0/gtk.css`, the only way to
   restyle libadwaita header bars? May it write dconf (`gtk-theme`, `button-layout`)
   for GTK apps not started by Sash? The recommendation is neither for now.
7. **Fonts:** may Manrope (OFL) be installed in /usr/share/fonts by
   tools/install-sash.sh so GTK can use it, or should the theme fall back to the
   system UI font?
8. **Scope:** chrome only (the header bar, title buttons, frame, accent), or a full
   restyle of GTK widgets in Sash's tokens (much larger)? Which apps matter most?
   Firefox (GTK 3, with its own tab-bar CSD), Files dialogs of other apps, or
   GNOME/libadwaita apps?
