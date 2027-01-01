<!-- SPDX-License-Identifier: Apache-2.0 -->
# Development

Building, testing and the debug tools of sash-wm (moved from the README).

## Build and run

```sh
cargo build
cargo clippy --all-targets -- -D warnings
cargo fmt --check
cargo test
cargo test --features debug-record
cargo deny check
```

Nested inside an existing Wayland session (for example Hyprland):

```sh
RUST_LOG=sash_wm=debug cargo run -p sash-wm
```

sash-wm logs the name of its own Wayland socket. Start clients against it
with `WAYLAND_DISPLAY=<socket> <client>`.

On the hardware, from a text console (M9; only by the owner's checklist
`docs/m9-stage-c.md` on the real machine, with `tools/stage-c.sh`; tested in a VM, see
`tools/vm/README.md`):

```sh
sash-wm                               # mod is Super; Super+Shift+E quits
sash-wm --exit-after 20               # debug builds: a watchdog that quits after 20 s
sash-wm --mode 5120x1440@60           # debug builds: this mode instead of the rule
SASH_DEBUG_REJECT_MODES=5120x1440@240 sash-wm   # debug builds: fail these test commits (DP-1:WxH@R: one connector)
SASH_DEBUG_REJECT_ALL_MODES=1 sash-wm           # debug builds: fail every test commit
tools/stage-c.sh 20 run1 --mode 5120x1440@60   # the owner's stage C runs
```

Debug recording for bugs on real hardware (feature `debug-record`, debug builds only;
see docs/DEBUG.md):

```sh
cargo build -p sash-wm --features debug-record
SASH_DEBUG_RECORD=~/.cache/sash/debug target/debug/sash-wm   # mod+F11 writes a bundle
tools/replay.sh ~/.cache/sash/debug/bundle-<time>           # replay it headless
```

The backend is chosen from the environment: nested (winit) when `WAYLAND_DISPLAY` or
`DISPLAY` is set, DRM in a local console session (`XDG_SESSION_ID`, `XDG_SEAT` and
`XDG_VTNR` all set; a remote login is refused). `--backend winit|drm` overrides it.
The mode is the panel's native resolution at its highest refresh rate, each candidate
checked with a test commit first (rules in CLAUDE.md).

### start-sash

`start-sash` (data/start-sash, a shell script; installed as `/usr/bin/start-sash` by
`tools/install-sash.sh`) starts the installed Sash from a terminal. It takes no options.

| Typed | What happens |
| --- | --- |
| on a text console | `/usr/bin/sash-wm --backend drm`, as `data/sash.desktop` does at a login |
| in another desktop | Sash in a window |
| inside Sash, or on a console while this user's Sash runs on another | it says so, exit 1 |
| over ssh, with no console, or with sash-wm missing | it says so, exit 1 |

Where the login made no session bus (OpenRC, for one), it starts Sash inside
`dbus-run-session`. It starts no other services itself: sash-wm, the shell, D-Bus and systemd
do that the same way after every login (docs/plan.md, "start-sash").

**Saved passwords.** The keyring opens by itself only when the login hands it the password, and
on a text console only `/etc/pam.d/login` can do that. Without it nothing is lost: the keyring
starts locked and Sash asks for its password once, right after the login. To have it open by
itself, add these lines to `/etc/pam.d/login` as root, each after the other lines of its kind.
Keep a root shell open until a login on another console has worked. For oo7:

```text
-auth     optional  pam_oo7.so
-session  optional  pam_oo7.so auto_start
```

For GNOME Keyring, the same two with `pam_gnome_keyring.so`. Use only the one that is installed.
Login managers whose own file includes `login` (ly and sash-dm do) then run the module twice;
that has not been tried.

The keyring service itself needs nothing: Sash starts the installed one at the login if it does
not run yet (docs/plan.md, "Session services for every login").

## Keyboard layout and displays

The keyboard layout follows `XKB_DEFAULT_LAYOUT`, `XKB_DEFAULT_VARIANT`,
`XKB_DEFAULT_OPTIONS` (and the other `XKB_DEFAULT_*`); nothing is read from system
configuration. `tools/drm-probe.py [--all-modes]` lists DRM devices, connectors,
modes and planes with queries only (no DRM master, no mode set).

## Synthetic input (debug builds)

Debug builds open `$XDG_RUNTIME_DIR/sash-wm-input-<wayland socket>.sock` (mode 0600).
Each line is one command, answered with `ok` or `error: ...`:

```text
motion <x> <y>                                  pointer to (x, y), output coordinates
button <left|right|middle|code> <press|release>
key <evdev code> <press|release>                e.g. 56 = left Alt
```

Release builds contain neither this nor the capture code: `tools/check-release.sh`
checks the release binary (CI runs it).

## Screenshots (debug builds)

```sh
SASH_CAPTURE_DIR=/tmp/shots cargo run -p sash-wm &
kill -USR1 <sash-wm pid>     # writes /tmp/shots/sash-wm-capture-1.png
```

sash-wm renders its current output once more into an offscreen buffer and
writes it as a PNG; the host screen is never read. Release builds ignore
SIGUSR1.

## Measurement and similarity tools

- `tools/measure/`: scripted measurements through the synthetic input. Build the
  measurement binary (optimized, debug assertions on) with
  `source tools/measure/common.sh && build_measure`, then run
  `tools/measure/run-drags.sh <log>` (drags on three foot windows),
  `tools/measure/run-popup.sh <log> <capture dir>` (pavucontrol menu while dragging),
  `tools/measure/run-resize.sh <log> <steps> <client...>` (configure to first buffer at
  the new size, keyboard resizes) or
  `tools/measure/idle.sh <log> <windows> <seconds>` (idle CPU and memory, release
  build). Each prints frame-time and frame-interval statistics from the log.
- `tools/similarity/`: the per-milestone similarity check against Smithay's examples.
  In a venv with `pip install copydetect==0.5.0` and a clone of Smithay at tag
  `v0.7.0`: `python -I tools/similarity/summary.py sash-wm/src <smithay clone> 25 30 4`;
  `tools/similarity/pair.py <sash file> <reference file> 25 30` shows what matched.

## Debian 13 (trixie) packages

- Build: `build-essential pkg-config libxkbcommon-dev libseat-dev libinput-dev libudev-dev libgbm-dev`
- Runtime: `libseat1 libinput10 libudev1 libgbm1 libxkbcommon0`; loaded with dlopen:
  `libwayland-client0` (nested and tests), `libegl1` and a GL driver (Mesa
  `libegl-mesa0 libgles2 libgl1-mesa-dri`, or the NVIDIA driver)

## Updating the toolchain

The Rust version is pinned exactly in `rust-toolchain.toml`. To update:

1. `rustup check` to see the current stable version.
2. Change `channel` in `rust-toolchain.toml` to that exact version (for example `"1.100.0"`).
3. Run the full check list above, plus the Debian trixie container build.
4. Commit the toolchain change on its own, with the check output in the commit message.
