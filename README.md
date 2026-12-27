<!-- SPDX-License-Identifier: Apache-2.0 -->
<h1 align="center">Sash</h1>
<p align="center">A Wayland desktop environment written in Rust.</p>
<p align="center">
  <a href="LICENSE"><img alt="Licence: Apache-2.0" src="https://img.shields.io/badge/licence-Apache--2.0-5EC4BE"></a>
  <img alt="Rust, edition 2024" src="https://img.shields.io/badge/rust-2024-5EC4BE">
  <img alt="Status: early" src="https://img.shields.io/badge/status-early-lightgrey">
</p>
<p align="center">
  <a href="#pictures">Pictures</a> |
  <a href="#installing">Installing</a> |
  <a href="#building-and-running">Building and running</a> |
  <a href="docs/keybinds.md">Keybinds</a> |
  <a href="#status">Status</a> |
  <a href="docs/design.md">Design</a>
</p>

![The Sash desktop in the dark theme: Files, Calendar and the Text Editor open over a wallpaper of hills at dusk, with the dock at the bottom](docs/screenshots/readme/desktop.webp)

## About

Sash is a whole desktop: the window manager, the dock and the launcher, notifications,
the lock and login screens, Settings, and the apps you need every day. All of it is
written for Sash, in Rust, on one small UI toolkit of its own. There is no GTK or Qt in
it and no configuration file to edit.

Windows are either **tiled** or **floating**, and every window can move between the two
without losing its place. Those are the only two modes, on purpose.

Sash is careful about what programs may do. The dock, the launcher and Settings get
their powers only because Sash started them itself; no other program can draw a panel,
read the clipboard behind your back or grab the keyboard. Text that comes from apps,
such as window titles and notifications, is never logged.

## Pictures

### Windows

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/readme/tiled.webp" alt="Three tiled windows with even gaps: the Text Editor, Files and the System monitor"></td>
    <td width="50%"><img src="docs/screenshots/readme/snapped.webp" alt="Light theme: Gallery on the left half of the screen, Files and the Text Editor in the two right quarters, and the Calculator floating on top"></td>
  </tr>
  <tr>
    <td align="center">Tiled</td>
    <td align="center">Snapped to a half and two quarters, with one floating</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/readme/window-switcher.webp" alt="The window switcher: a row of live previews, one for each open window, with Calendar selected"></td>
    <td><img src="docs/screenshots/readme/workspace-switcher.webp" alt="The workspace switcher: a row of cards, one for each workspace, with its windows inside"></td>
  </tr>
  <tr>
    <td align="center">The window switcher, Alt+Tab</td>
    <td align="center">The workspace switcher, Super+Tab</td>
  </tr>
</table>

### The dock and the launcher

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/readme/launcher.webp" alt="The launcher: pinned apps and a folder in a grid, recent files, and the account and power buttons below"></td>
    <td width="50%"><img src="docs/screenshots/readme/launcher-search.webp" alt="The launcher searching for the letters c and a, with apps, settings and files found"></td>
  </tr>
  <tr>
    <td align="center">The launcher</td>
    <td align="center">Search finds apps, settings, files and sums</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/readme/quick-settings.webp" alt="Quick settings: Wi-Fi, Bluetooth, do not disturb, dark mode, volume, brightness, the layout switch and the song that plays"></td>
    <td><img src="docs/screenshots/readme/clock-panel.webp" alt="The clock panel: three notifications, a month calendar and today's events"></td>
  </tr>
  <tr>
    <td align="center">Quick settings</td>
    <td align="center">Notifications and the calendar</td>
  </tr>
</table>

<details>
<summary><b>More of the desktop</b>: the dock's menu, the window bar, toasts, emoji, the tray, screenshots, light theme</summary>
<br>

![The menu on the dock's Files icon, with live previews of its two windows](docs/screenshots/readme/dock-menu.webp)

*The dock's menu on an app, with live previews of its windows.*

![A Files window with its buttons, path and tools in the window bar, and the bar's menu open](docs/screenshots/readme/window-bar.webp)

*An app's tools sit in the window bar. A right click on it opens the window's menu.*

![The emoji picker open over the Text Editor](docs/screenshots/readme/emoji.webp)

*The emoji picker, mod+.*

![The screenshot tool with an area of the screen chosen, and its toolbar with Area, Window and Screen](docs/screenshots/readme/screenshot-tool.webp)

*The screenshot tool.*

![Three notifications on the light theme: a message with a Reply button, a finished film and a reminder](docs/screenshots/readme/toasts.webp)

*Notifications as they come in.*

![The popup above the dock with the icons of apps running in the background](docs/screenshots/readme/tray.webp)

*Apps running in the background: some in the dock, the rest behind the arrow.*

![Quick settings in the light theme](docs/screenshots/readme/quick-settings-light.webp)

*Quick settings in the light theme.*

![The same desktop in the light theme](docs/screenshots/readme/desktop-light.webp)

*The desktop in the light theme.*

</details>

### Lock and login

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/readme/lock-screen.webp" alt="The lock screen: a large clock over the wallpaper, a calendar, three apps with new notifications, the song that plays and the time in three cities"></td>
    <td width="50%"><img src="docs/screenshots/readme/login-screen.webp" alt="The login screen: the same clock, wallpaper and widgets, a password field, and pickers for the person and the session"></td>
  </tr>
  <tr>
    <td align="center">The lock screen</td>
    <td align="center">The login screen, with the look of the person who logs in</td>
  </tr>
</table>

### Apps

<table>
  <tr>
    <td width="50%"><img src="docs/screenshots/readme/files.webp" alt="Files showing a folder of pictures"></td>
    <td width="50%"><img src="docs/screenshots/readme/settings.webp" alt="Settings, the Appearance page: theme, accent colour and glass"></td>
  </tr>
  <tr>
    <td align="center">Files</td>
    <td align="center">Settings</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/readme/calendar.webp" alt="Calendar showing a week with events from three calendars"></td>
    <td><img src="docs/screenshots/readme/gallery.webp" alt="Gallery in the light theme, with pictures grouped by day"></td>
  </tr>
  <tr>
    <td align="center">Calendar</td>
    <td align="center">Gallery</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/readme/text-editor.webp" alt="The Text Editor with a shell script, a folder at the side and a small map of the file"></td>
    <td><img src="docs/screenshots/readme/software.webp" alt="Software in the light theme: an app shown big and more apps below"></td>
  </tr>
  <tr>
    <td align="center">Text Editor</td>
    <td align="center">Software</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/readme/system-monitor.webp" alt="The System monitor: running apps and what they use, with the details of one of them"></td>
    <td><img src="docs/screenshots/readme/calculator.webp" alt="The Calculator in the light theme with its history open"></td>
  </tr>
  <tr>
    <td align="center">System monitor</td>
    <td align="center">Calculator</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/readme/terminal.webp" alt="The Terminal with three tabs, coloured output and a chart of the week's wind drawn in text"></td>
    <td><img src="docs/screenshots/readme/terminal-search.webp" alt="The Terminal in the light theme, searching for the word wind, with every place it was found marked"></td>
  </tr>
  <tr>
    <td align="center">Terminal</td>
    <td align="center">Search in the Terminal, light theme</td>
  </tr>
</table>

<details>
<summary><b>More of the apps</b>: the Disk Map, more of Settings, archives, the picture viewer, an app's page, the Terminal</summary>
<br>

![The Disk Map in Settings: every folder as a box as large as the space it takes](docs/screenshots/readme/settings-disk-map.webp)

*Settings, the Disk Map: what fills the disk.*

![Settings, the Desktop and dock page](docs/screenshots/readme/settings-desktop.webp)

*Settings, Desktop and dock.*

![Settings, the Lock screen page with a preview](docs/screenshots/readme/settings-lock-screen.webp)

*Settings, Lock screen.*

![The menu on an archive in Files, with Extract here and Extract to](docs/screenshots/readme/files-archive.webp)

*Files: the menu on an archive.*

![The Compress dialog in Files, in the light theme](docs/screenshots/readme/files-compress.webp)

*Files: Compress.*

![A picture open in Gallery with its details beside it](docs/screenshots/readme/gallery-viewer.webp)

*Gallery: one picture and its details.*

![An app's page in Software with screenshots and an Install button](docs/screenshots/readme/software-app.webp)

*Software: an app's page.*

![The processor's page in the System monitor](docs/screenshots/readme/system-monitor-cpu.webp)

*System monitor: the processor.*

![Calendar showing a month](docs/screenshots/readme/calendar-month.webp)

*Calendar: a month.*

![The Terminal with the name of a file underlined and a note that Ctrl and a click opens it in the Text Editor at line 12](docs/screenshots/readme/terminal-link.webp)

*Terminal: a file and its line, opened with Ctrl+click.*

![Two tiles: the Text Editor on the left and the Terminal with its tabs on the right](docs/screenshots/readme/terminal-tiled.webp)

*Terminal: in a tile beside the Text Editor.*

</details>

Every picture is drawn by Sash itself, by the real shell and the real apps, on a made-up
computer: the person, files, apps, networks and pictures in them do not exist.

## Features

**Windows**

- Tiling and floating per window, with lossless switching: float all, tile all and back,
  and the layout is the same. A new tile splits the one you work in.
- Snapping to halves, quarters and maximized, by dragging to an edge or with the
  keyboard, with a preview of where the window will land.
- Workspaces for each display, made and removed as you need them.
- Focus follows the pointer, or click to focus. A new window does not take the keyboard
  while you type.
- Animations that never make you wait, and can be switched off.

**The desktop**

- The dock: pinned and running apps, workspaces, app status icons, network, sound and
  the clock. At the bottom, left or right, and it can hide itself.
- The launcher: apps in folders, and a search that finds apps, settings, files and sums.
- Quick settings, notifications with replies and a list, an emoji picker, a screenshot
  tool, media controls and items on the desktop.
- A lock screen with your own picture, clock and widgets.
- Screen sharing and file dialogs for other apps, through the desktop portal. Sash asks
  you every time an app wants to share the screen.
- X11 apps through Xwayland, started only when one needs it.

**The apps**

| App | What it does |
| --- | --- |
| Files | Tabs, search, drives, the Trash with Undo, making and opening archives |
| Settings | Everything Sash can be set to, and a map of what fills the disk |
| Software | Finds, installs and updates Flatpak apps from Flathub |
| Text Editor | Tabs, a folder at the side, find and replace, highlighting for Markdown, shell scripts, TOML, INI and JSON |
| Gallery | Pictures and videos by date, with simple editing |
| System monitor | Apps and processes, and what the computer is doing |
| Terminal | A shell with colours, history and safe pasting; tabs, search, and links that open with Ctrl+click |
| Calculator | Basic and scientific, history, units and currency |
| Calendar | Calendars on your computer, and read-only ones by link |

## Status

Sash is young. It runs and is usable for testing, but it is not ready to be your only
desktop yet.

- **Hardware:** it runs on one real computer (NVIDIA, a 5120x1440 display). Other
  graphics cards are tested only in a virtual machine or not at all.
- **Several displays:** built and tested without real displays; not yet tried with two
  real ones.
- **Scaling:** 100% to 200% in steps of 25%. X11 apps look soft above 100%.
- **The login screen** (`sash-dm`) is new and has run only by hand. Nothing switches it
  on for you: read [docs/sash-dm.md](docs/sash-dm.md) first. Other login managers can
  start Sash too.
- **Accessibility:** everything can be reached with the keyboard. Settings and the
  launcher work with the Orca screen reader; the rest does not yet.
- **Input methods** (for Chinese, Japanese and others) and right-to-left text are not
  properly supported yet.
- **Packages:** for Arch Linux and what is based on it, in a first small test
  ([Installing](#installing)). On anything else, build from source.
- **Target:** Debian 13 (trixie). Development happens on Arch Linux.

## Installing

On Arch Linux and what is based on it, such as CachyOS:

```sh
curl -fsSLO https://raw.githubusercontent.com/C1ht/sash/main/tools/get-sash.sh && bash get-sash.sh http://79.175.93.120:8090
```

The packages are in a first small test: Sash has run on very few computers, so expect rough edges
and keep the desktop you have. The script checks the key of the packages, says what it will do and asks
before it changes anything. It adds Sash's repository to pacman, updates your system and installs
Sash beside your present desktop; choose **Sash** at your next login.

- **Update:** `sudo pacman -Syu`, then log out and in.
- **Remove:** `bash get-sash.sh --remove`, from your other desktop.

## Building and running

You need Rust (the exact version is pinned in `rust-toolchain.toml`; rustup picks it up)
and these libraries:

- **Debian 13:** `build-essential pkg-config libxkbcommon-dev libseat-dev libinput-dev
  libudev-dev libgbm-dev libpam0g-dev libpipewire-0.3-dev libspa-0.2-dev libclang-dev
  libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev`
- **Arch Linux:** `base-devel libxkbcommon seatd libinput systemd-libs mesa pam
  libpipewire clang gstreamer gst-plugins-base`

```sh
tools/install-sash.sh
```

This builds everything as you, then asks for sudo once to install it. The programs go to
`/usr/bin`, owned by root, because Sash gives its powers only to programs it finds there.
It also adds a "Sash" session to the login managers that read
`/usr/share/wayland-sessions`. It never changes which login manager you use.

Then choose Sash when you log in, or type this in a terminal:

```sh
start-sash
```

- **On a text console** (Ctrl+Alt+F3, log in) it starts the desktop.
- **In a terminal of another desktop** it opens Sash in a window, to try it.

No login manager is needed. [docs/development.md](docs/development.md#start-sash) says how to
have your saved passwords open by themselves then.

A few keys to start with (`mod` is Super, or Alt when Sash runs in a window):

| Keys | Action |
| --- | --- |
| mod+Space | Open the launcher |
| mod+Return | Open the Terminal |
| mod+C | Close the window |
| mod+F | Switch the window between tiled and floating |
| mod+arrows | Tiled: move the focus. Floating: snap the window |
| mod+Shift+arrows | Move a tile |
| mod+1 to mod+9 | Go to a workspace |
| Alt+Tab | Switch windows |
| Print or mod+Shift+S | Take a screenshot |
| mod+L | Lock the screen |
| mod+Shift+E | Quit |

Every key is in [docs/keybinds.md](docs/keybinds.md). Ctrl+Alt+F1 to F12 always switch
consoles.

## Project layout

| Crate | What it is |
| --- | --- |
| `sash-wm` | The compositor and window manager, built on [Smithay](https://github.com/Smithay/smithay) |
| `sash-shell` | The dock, the launcher, quick settings, notifications, the lock screen (one program) and the login screen |
| `sash-dm` | The display manager |
| `sash-settings`, `sash-files`, `sash-software`, `sash-text-editor`, `sash-gallery`, `sash-system-monitor`, `sash-calculator`, `sash-calendar`, `sash-terminal` | The apps |
| `sash-ui` | The UI toolkit they are all made with |
| `sash-text` | Text shaping and rendering |
| `sash-theme` | The colours and sizes of the design, light and dark |

The design itself (colours, sizes, motion) is in [docs/design.md](docs/design.md); how
the work is planned and what was decided is in [docs/plan.md](docs/plan.md). What Sash
trusts, and why, is in [docs/trust.md](docs/trust.md). Tests, debug tools and
measurements: [docs/development.md](docs/development.md).

## Thanks

- **[Smithay](https://github.com/Smithay/smithay)**, the building blocks for Wayland
  compositors that sash-wm stands on.
- **[swash](https://github.com/dfrg/swash)**, **[tiny-skia](https://github.com/linebender/tiny-skia)**
  and **[resvg](https://github.com/linebender/resvg)** for text, drawing and icons.
- **[zbus](https://github.com/dbus2/zbus)** for D-Bus, and
  **[GStreamer](https://gstreamer.freedesktop.org/)** for video.
- **[DM Sans](https://github.com/googlefonts/dm-fonts)** and
  **[JetBrains Mono](https://github.com/JetBrains/JetBrainsMono)**, the typefaces, and
  **[Tabler Icons](https://tabler.io/icons)**, the interface icons.

## Licence

Apache-2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
