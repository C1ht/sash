<!-- SPDX-License-Identifier: Apache-2.0 -->
<h1 align="center">Sash</h1>
<p align="center">A Wayland desktop environment written in Rust.</p>
<p align="center">
  <a href="LICENSE"><img alt="Licence: Apache-2.0" src="https://img.shields.io/badge/licence-Apache--2.0-5EC4BE"></a>
  <img alt="Rust, edition 2024" src="https://img.shields.io/badge/rust-2024-5EC4BE">
  <img alt="Status: early" src="https://img.shields.io/badge/status-early-lightgrey">
</p>
<p align="center">
  <a href="#building-and-running">Building and running</a> |
  <a href="docs/keybinds.md">Keybinds</a> |
  <a href="#status">Status</a> |
  <a href="docs/design.md">Design</a>
</p>

![Three terminals tiled, with the dock at the bottom](docs/screenshots/readme-tiled.png)

## About

Sash is a whole desktop: the compositor, the dock and the launcher, the notification
centre and the Settings app. All of it is written for Sash, in Rust, on one small UI
toolkit of its own. There is no GTK or Qt in it and no configuration file to edit.

Windows are either **tiled** (a binary space partition: each new window splits the
tile under the pointer) or **floating**, and every window can move between the two
without losing its place. Those are the only two modes, on purpose. Floating windows
snap to halves and quarters, and switching the whole screen between tiling and
floating gives back the exact layout you had.

Sash is careful about what programs may do. The dock, the launcher and Settings get
their powers only because Sash started them itself; no other program can draw a
panel, read the clipboard behind your back or grab the keyboard. Text that comes
from apps, such as window titles and notifications, is never logged.

## Features

- **Tiling and floating** per window, with lossless switching: float all, tile all
  and back, and the tree is the same.
- **Snapping** to halves, quarters and maximized, by dragging to an edge or with the
  keyboard, with a preview of where the window will land.
- **New windows open where you look**: a new tile splits the tile under the pointer.
  Only windows you started take focus; nothing steals it while you type.
- **Focus follows the pointer** (sloppy, never on a window that merely slides under
  it), or click to focus.
- **Server-side title bars** with rounded corners, even gaps, dimmed inactive
  windows and smooth, interruptible animations that never make you wait.
- **The dock**: pinned and running apps with their state, minimized windows,
  reordering by drag, a menu per app, and the clock, network and volume.
- **The launcher**: search apps and files, pinned apps, recent files.
- **Quick settings**: dark mode, Do not disturb, Keep awake, Wi-Fi, Bluetooth,
  volume, microphone and brightness.
- **Notifications**: Sash is the session's notification server, with banners and a
  list in the calendar.
- **The tray**: app status icons (StatusNotifierItem) and their menus.
- **Settings**: appearance (light, dark, accent colours, background blur),
  wallpaper, the dock, sound, network, Bluetooth and more.
- **Clipboard and drag and drop** between apps, with no clipboard managers that
  could read everything you copy.
- **Runs on real hardware** (DRM/KMS, libseat, libinput) or nested in another
  Wayland session, and recovers from a lost GPU context without losing windows.

## Gallery

<table>
  <tr>
    <td><img src="docs/screenshots/readme-launcher.png" alt="The launcher open over the terminals"></td>
    <td><img src="docs/screenshots/readme-calendar.png" alt="The calendar with two notifications, and their banners"></td>
  </tr>
  <tr>
    <td align="center">The launcher</td>
    <td align="center">The calendar and notifications</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/readme-settings.png" alt="Settings, the Appearance page"></td>
    <td><img src="docs/screenshots/readme-light.png" alt="The light theme"></td>
  </tr>
  <tr>
    <td align="center">Settings</td>
    <td align="center">The light theme</td>
  </tr>
  <tr>
    <td><img src="docs/screenshots/readme-quick.png" alt="Quick settings"></td>
    <td></td>
  </tr>
  <tr>
    <td align="center">Quick settings (in a VM: no Wi-Fi, Bluetooth or sound hardware)</td>
    <td></td>
  </tr>
</table>

All pictures are real screenshots of Sash running in a Debian 13 virtual machine
(`tools/vm/showcase.py`).

## Status

Sash is young. It runs and is usable for testing, but it is not ready to be your
only desktop yet.

- **Hardware:** tested in a virtual machine and nested in another compositor on
  every change; first runs on real hardware (NVIDIA, a 5120x1440 panel) are done.
- **Monitors:** one monitor for now.
- **Scaling:** everything is drawn and tested at scales 1, 1.5 and 2; the output
  itself runs at scale 1 until fractional scaling is wired up.
- **Xwayland:** not supported; Wayland apps only.
- **Workspaces:** not yet.
- **Configuration:** everything is set in Settings; there is no config file.
- **Accessibility and input methods:** keyboard navigation works everywhere; screen
  readers and input methods (IME) are not supported yet.
- **Packages:** none for now; build from source. The focus is on making Sash work
  well first.
- **Target:** Debian 13 (trixie); everything builds with what trixie ships.

## Building and running

You need Rust (the exact version is pinned in `rust-toolchain.toml`; rustup picks it
up) and these libraries:

- **Debian 13:** `build-essential pkg-config libxkbcommon-dev libseat-dev libinput-dev
  libudev-dev libgbm-dev`
- **Arch Linux:** `base-devel libxkbcommon seatd libinput systemd-libs mesa`

```sh
cargo build --release
```

The dock, the launcher and Settings are separate programs that sash-wm starts
itself, from `/usr/bin` only (that is how they get their powers). Install them there,
root-owned:

```sh
sudo install -o root -g root -m 0755 target/release/sash-shell target/release/sash-settings /usr/bin/
```

Debug builds can look in another directory instead: `SASH_DEBUG_PROGRAM_DIR=target/debug`.

**Nested** in another Wayland session, to try it out:

```sh
cargo run --release -p sash-wm
```

**On real hardware**, from a text console (Ctrl+Alt+F3, log in), run
`target/release/sash-wm`. Super+Shift+E quits, and Ctrl+Alt+F1 to F12 always switch
consoles.

A few keys to start with (`mod` is Super on hardware, Alt when nested):

| Keys | Action |
| --- | --- |
| mod+Space | Open the launcher |
| mod+Return | Start a terminal |
| mod+Q | Close the window |
| mod+F | Switch the window between tiled and floating |
| mod+H / J / K / L | Move focus left, down, up, right |
| mod+Left / Right / Up | Snap left, right, maximize |
| mod+Shift+E | Quit |

Every key is in [docs/keybinds.md](docs/keybinds.md).

## Project layout

| Crate | What it is |
| --- | --- |
| `sash-wm` | The compositor, built on [Smithay](https://github.com/Smithay/smithay) |
| `sash-shell` | The dock, the launcher, quick settings, notifications and the tray (one program) |
| `sash-settings` | The Settings app |
| `sash-ui` | The UI toolkit the apps are made with (CPU drawing, keyboard navigation) |
| `sash-text` | Text shaping and rendering |
| `sash-theme` | The colours and sizes of the design, light and dark |

The design itself (colours, sizes, motion) is in [docs/design.md](docs/design.md);
how the work is planned and what was decided is in [docs/plan.md](docs/plan.md) and
[docs/STATUS.md](docs/STATUS.md). Tests, debug tools and measurements:
[docs/development.md](docs/development.md).

## Thanks

- **[Smithay](https://github.com/Smithay/smithay)**, the building blocks for Wayland
  compositors that sash-wm stands on.
- **[swash](https://github.com/dfrg/swash)**, **[tiny-skia](https://github.com/linebender/tiny-skia)**
  and **[resvg](https://github.com/linebender/resvg)** for text, drawing and icons.
- **[zbus](https://github.com/dbus2/zbus)** for D-Bus.
- **[Manrope](https://github.com/sharanda/manrope)**, the typeface, and
  **[Tabler Icons](https://tabler.io/icons)**, the interface icons.

## Licence

Apache-2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
