<!-- SPDX-License-Identifier: Apache-2.0 -->
# Screen reader support: investigation (2026-12-20)

The owner asked (2026-12-20) for the accessibility investigation to start. CLAUDE.md
("Shell and sash-ui (M17, owner, after M16)") made roles, labels, states and the focus
model part of sash-ui from day one, recorded the AccessKit adapter as a known limit, and
put a candidate gate in docs/v1.md: "a screen reader is usable for the shell and
Settings". docs/m16-investigation.md (B1) measured AccessKit once and named the open
compositor question (Orca's keys on Wayland). This report answers how a screen reader
works on a Wayland desktop today, what AccessKit gives and costs, what sash-wm and the
shell must add, what it does to Sash's trust and privacy rules, and proposes milestones.
No code; nothing is built until the owner answers the questions at the end.

## 1. How screen readers work on Linux and Wayland today

### 1.1 The pieces

| Piece | What it does | Trixie |
|---|---|---|
| The accessibility bus | A second, private D-Bus bus. `at-spi-bus-launcher` is started on demand by the session bus (service `org.a11y.Bus`, method `GetAddress`) and starts `at-spi2-registryd` on the new bus | at-spi2-core 2.56.2 |
| `org.a11y.Status` | Properties on the session bus object `/org/a11y/bus`: `IsEnabled` ("someone wants trees") and `ScreenReaderEnabled`; both read/write, mirrored into the GSettings keys `toolkit-accessibility` and `screen-reader-enabled` | at-spi2-core |
| Apps | Each app registers its tree on the a11y bus (AT-SPI2 interfaces `org.a11y.atspi.Accessible`, `Component`, `Action`, `Text`, `EditableText`, `Value`, `Selection`, `Cache`, `Application`) and sends events (focus, state, text changes) | GTK 3 via `libatk-adaptor`, GTK 4 itself, Qt's own bridge, Firefox and Chromium their own |
| Orca | The screen reader (Python). Reads trees and events over AT-SPI, speaks through speech-dispatcher (espeak-ng by default), braille through BRLTTY | orca 48.1 |
| Keyboard | Orca has its own commands (the Orca modifier, Insert or Caps Lock, plus a key; the keypad for flat review) and echoes typed keys. It needs to see and sometimes swallow keys **before** the focused app | see 1.2 |

On X11 Orca got keys through XInput or the AT-SPI device event controller, to which
toolkits forwarded their key events. On Wayland no client sees another client's keys,
and GTK 4 never forwarded keys, so Orca's commands did not work in GTK 4 apps on
Wayland for years ([mutter#2078](https://gitlab.gnome.org/GNOME/mutter/-/issues/2078),
[RHEL-65520](https://issues.redhat.com/browse/RHEL-65520)).

Orca learns focus from the apps' own AT-SPI events, not from the compositor. Without any
compositor help it already speaks what gets focus as the user Tabs around; what is
missing is its own commands, key echo and anything that needs global screen coordinates.

### 1.2 The keyboard path: `org.freedesktop.a11y.KeyboardMonitor`

The answer GNOME 48 shipped, and KDE and niri followed, is a session-bus interface served
by the compositor:

- Bus name `org.freedesktop.a11y.Manager`, object `/org/freedesktop/a11y/Manager`,
  interface `org.freedesktop.a11y.KeyboardMonitor` (mutter's
  `data/dbus-interfaces/org.freedesktop.a11y.xml`;
  [mutter `meta-a11y-manager.c`](https://sources.debian.org/src/mutter/51.0-3/src/backends/meta-a11y-manager.c)).
- Methods: `WatchKeyboard` / `UnwatchKeyboard` (receive every key, still delivered
  normally), `GrabKeyboard` / `UngrabKeyboard` (receive every key, withheld from
  everything else, Caps Lock state included), `SetKeyGrabs(modifiers: au keysyms,
  keystrokes: a(uu) keysym + modifier mask)` (only these are withheld; a grabbed
  modifier pressed alone is swallowed unless pressed twice within about the key repeat
  delay, then the second press is normal: that is how Orca users still get Caps Lock).
  Everything lasts until the caller undoes it or its bus connection closes.
- Signal `KeyEvent(released b, state u, keysym u, unichar u, keycode q)`, sent to that
  caller only.
- A second interface, `org.freedesktop.a11y.PointerLocator` (`QueryPointer`,
  `PointerPositionChanged`), lets a newer Orca find what is under the pointer (mouse
  review); it is not in trixie's Orca 48.
- libatspi 2.56 (trixie) uses it by itself: `atspi_device_new_full()` picks the
  "a11y manager device" whenever `WAYLAND_DISPLAY` is set, requests the bus name
  `<app id>.KeyboardMonitor` and calls `WatchKeyboard` at once
  ([`atspi-device.c`, `atspi-device-a11y-manager.c`](https://sources.debian.org/src/at-spi2-core/2.56.2-1+deb13u2/atspi/)).
  Orca 48.1 calls `Atspi.Device.new_full("org.gnome.Orca")`
  ([`input_event_manager.py`](https://sources.debian.org/src/orca/48.1-1+deb13u2/src/orca/input_event_manager.py)),
  so on Wayland it owns `org.gnome.Orca.KeyboardMonitor` and **watches every key**.
- Who may call it:
  - mutter allows only the current owner of the name `org.gnome.Orca.KeyboardMonitor`
    (`meta_dbus_access_checker_allow_sender`), or everyone in "unsafe mode". Any
    unsandboxed process of the user can take that name first; Flatpak apps cannot
    (their bus is filtered).
  - niri, a Smithay compositor, implements both interfaces with zbus and checks no caller
    at all ([niri `src/dbus/freedesktop_a11y.rs`](https://github.com/YaLTeR/niri/blob/main/src/dbus/freedesktop_a11y.rs),
    which cites KWin's `src/a11ykeyboardmonitor.cpp` as its other reference).
  - KWin has its own implementation (`src/a11ykeyboardmonitor.cpp`; the release it
    first shipped in was not checked; trixie ships Plasma 6.3); KDE bugs
    [506078](https://bugs.kde.org/show_bug.cgi?id=506078) and
    [512189](https://bugs.kde.org/show_bug.cgi?id=512189) show the modifier rules are
    easy to get wrong.
- Neither mutter nor niri stop it while the screen is locked: Orca hears the lock
  screen's password keys like any other key.

Other approaches, for the record:
- COSMIC's private Wayland protocol `cosmic-atspi-v1`
  ([wayland.app](https://wayland.app/protocols/cosmic-atspi-unstable-v1)): the
  compositor hands key events to a privileged helper that bridges to AT-SPI.
- libei for accessibility ([libei#34](https://gitlab.freedesktop.org/libinput/libei/-/issues/34)):
  discussed, not adopted.
- Newton, Matt Campbell's Wayland-native architecture for GNOME on top of AccessKit
  (apps push trees to the compositor, which serves them to the screen reader):
  prototypes in 2024, protocols not final, no sign of upstreaming since
  ([GNOME a11y blog](https://blogs.gnome.org/a11y/2024/06/),
  [LWN](https://lwn.net/Articles/971541/)). Not something to build on now.

### 1.3 What Smithay 0.7 offers

Nothing for accessibility: no AT-SPI, no key monitor (checked in the 0.7.0 source). The
key path is sash-wm's own code in its keyboard handler, as niri's is.

### 1.4 What else a compositor must or must not do

- **Must:** keep the a11y bus reachable (the session bus and `XDG_RUNTIME_DIR` in the
  apps' environment); never set `NO_AT_BRIDGE=1` (turns GTK 3's bridge off) or
  `GTK_A11Y=none` (GTK 4's); give Orca its keys (1.2).
- **Should:** start the screen reader on a keybind and at login when the user wants it
  (GNOME: Super+Alt+S and the `screen-reader-enabled` key), and keep it running.
- **Must not need to:** announce window focus. Orca follows the focused app's
  `window:activate` and `state-changed:focused` events; sash-wm's job is only that the
  app knows it is focused (xdg `activated`, keyboard enter), which it already does.
- **Cannot do on Wayland:** give global coordinates. Apps know only window-relative
  positions, so AT-SPI "screen" extents are wrong for every Wayland app (GTK 4 too).
  Orca's flat review works within the window's own content; mouse review needs
  `PointerLocator` and a newer Orca.
- **Synthesized input:** Orca's "click" and "type" commands use AT-SPI's
  `generateMouseEvent`/`generateKeyboardEvent`, which do nothing on Wayland without a
  virtual input path. Orca falls back to AT-SPI actions (`DoAction`) where the app has
  them. Known limit; Sash offers no virtual input to it.

## 2. AccessKit

### 2.1 The crates

| Crate | Version | Licence | MSRV | What it does |
|---|---|---|---|---|
| accesskit | 0.25.2 | MIT OR Apache-2.0 | 1.87 | the tree types: `Node`, `Role`, `Action`, `TreeUpdate`; no dependencies by default but `uuid` (already in the tree) |
| accesskit_consumer | 0.39.3 | MIT OR Apache-2.0 | 1.87 | keeps the tree, works out text ranges, focus and events |
| accesskit_atspi_common | 0.21.2 | MIT OR Apache-2.0 | 1.87 | maps it to AT-SPI roles, states and interfaces |
| accesskit_unix | 0.24.2 | MIT OR Apache-2.0 | 1.87 | the adapter: the D-Bus side, features `async-io` (default) or `tokio` |
| atspi, atspi-common, atspi-proxies | 0.29.0, 0.13.0, 0.13.0 | Apache-2.0 OR MIT | 1.77.2 | AT-SPI types and proxies (the Odilia project) |

Released 2026-10-25 (accesskit) and 2026-12-06 (the others): maintained, by the
AccessKit project (Matt Campbell and others), used by egui, Slint, Bevy and Xilem
([repository](https://github.com/AccessKit/accesskit)). The pinned toolchain (1.99.1)
is far above every MSRV.

`accesskit_unix` asks for `zbus ^5.19` with `async-io`, exactly the zbus Sash already
pins (`=5.19.0`, `async-io`, `blocking-api`): one D-Bus stack, as docs/dbus-investigation.md
intended.

**New crates** (a throwaway crate outside the repository, `accesskit_unix` 0.24.2 with
`default-features = false, features = ["async-io"]` beside Sash's zbus line, its
`cargo tree -e normal,build` compared with the workspace's Cargo.lock; nothing built):
17 crates not in the tree today, every licence already on deny.toml's allow list:

| Crate | Version | Licence |
|---|---|---|
| accesskit | 0.25.2 | MIT OR Apache-2.0 |
| accesskit_consumer | 0.39.3 | MIT OR Apache-2.0 |
| accesskit_atspi_common | 0.21.2 | MIT OR Apache-2.0 |
| accesskit_unix | 0.24.2 | MIT OR Apache-2.0 |
| atspi | 0.29.0 | Apache-2.0 OR MIT |
| atspi-common | 0.13.0 | Apache-2.0 OR MIT |
| atspi-proxies | 0.13.0 | Apache-2.0 OR MIT |
| zbus-lockstep | 0.5.2 | MIT |
| zbus-lockstep-macros | 0.5.2 | MIT |
| zbus_xml | 5.2.1 | MIT |
| phf | 0.14.0 | MIT |
| phf_shared | 0.14.0 | MIT |
| phf_generator | 0.14.0 | MIT |
| phf_macros | 0.14.0 | MIT |
| static_assertions | 1.1.0 | MIT OR Apache-2.0 |
| foldhash | 0.2.0 | Zlib |
| futures-macro | 0.3.34 | MIT OR Apache-2.0 |

The rest (zbus and its async-io stack, serde, futures-lite, futures-util, async-channel,
async-executor, async-task, hashbrown 0.17, uuid) is already in Cargo.lock; the fresh
resolve picked a few newer patch releases of those, which the workspace lock does not
need. Binary size: M16 measured +4.04 MB stripped for the adapter on an empty binary
(0.24.1); in sash-shell, sash-settings and sash-files, which link zbus already, the
increase should be well under that (estimate, measured in step A1).

### 2.2 How it runs, and how it fits calloop

Read in the 0.24.2 source (`src/context.rs`, `src/adapter.rs`, `src/executor.rs`):

- **One thread per process**, made when the first `Adapter` is created: an
  `async-executor` run by `block_on`, holding one session-bus connection (zbus's
  `Builder::session()`, which falls back to `$XDG_RUNTIME_DIR/bus` when
  `DBUS_SESSION_BUS_ADDRESS` is unset, as in sash-wm's clean environment). No tokio. Every
  later `Adapter` in the process (one per window or panel) shares it.
- **Idle without a screen reader:** the thread watches `org.a11y.Status.IsEnabled` and
  does nothing else. Until it turns true, no a11y-bus connection, no tree, no update: the
  app's `update_if_active` closure is never even called. When it turns true the adapter
  connects to the a11y bus and asks the app for its tree; when false, it drops it.
- **Handlers run on that thread:** `ActivationHandler::request_initial_tree`,
  `ActionHandler::do_action`, `DeactivationHandler`. sash-ui's `Ui` is not `Send` (icons
  are `Rc`), so the handlers only post a message on a `calloop::channel` and return:
  `request_initial_tree` returns `None` (allowed: the adapter waits as "pending"), and
  the main loop then sends the whole tree through `update_if_active`, which the
  documentation says must then be a full tree. Actions come to the main loop the same
  way and become the same events a key or click makes. No executor in sash-ui, no
  blocking on the main loop.
- **Globals:** the app context and channel are process-wide `OnceLock`s: one bus per
  process. Tests that need different buses run in separate processes.
- **Failure:** an unrecoverable bus error panics **that thread** only ("Accessibility
  event loop failed"); with Sash's unwind panic strategy the app goes on, without
  accessibility. Nothing in accesskit_unix logs (no log, tracing or print calls in its
  source), so no client text reaches a log through it.
- **Passwords:** `accesskit_consumer` masks a `PasswordInput`'s value itself; sash-ui
  should still never hand it the real text (2.4).

### 2.3 What sash-ui's tree has and what AccessKit needs

sash-ui today (sash-ui/src/tree.rs, focus.rs, ui.rs): a tree with generational
`NodeId`s; roles Group, Label, Image, Button, TextField, Switch, Slider; the accessible
name (first-party text or `ClientText`); `Semantics` with the rectangle (logical,
surface-relative), focusable, focused, disabled, pressed, checked, a slider's value and
stops; one action, Activate; focus in document order with roving groups; a test fails on
an interactive widget with no name.

| Need | Today | Missing for a usable screen reader |
|---|---|---|
| Stable ids | slot + generation; a page built again gets new ids | AccessKit sees a rebuilt page as every node removed and added: Orca re-announces, loses its place. Either pages update in place or nodes get a stable key (parent key + a widget key) that maps to the same `accesskit::NodeId` across rebuilds |
| Roles | 7 | Window and Dialog (the root), Heading, List and ListItem (Files, Settings rows, results), Grid or ListBox (the launcher, desktop, Gallery), Menu, MenuItem, MenuItemCheckBox/Radio (context menus, tray menus), ComboBox (every picker, CLAUDE.md "enumerable values are pickers"), Tab and TabList (Files, Text Editor), CheckBox and RadioButton where they are drawn as such, ProgressIndicator (Software installs), Table/Row/Cell (System monitor), Toolbar, Status and Alert (banners, the Undo toast), PasswordInput, Link (Software's links), Tooltip, ScrollView |
| States | focused, disabled, pressed, checked, value | expanded/collapsed (pickers, menus, sidebars), selected (distinct from checked: list selection), modal, read-only, required/invalid (forms), busy, multiselectable, hidden or offscreen (scroll containers) |
| Actions | Activate | Focus, ScrollIntoView, Increment/Decrement and SetValue (sliders), Expand/Collapse, ShowContextMenu (the menu key), SetTextSelection and ReplaceSelectedText (text fields) |
| Text | field text as a string; caret only at the end or after a selected prefix | `TextRun` children with character lengths, positions and widths and word lengths (from sash-text's shaping), the caret and selection as text positions; without them Orca can read the value but not move by character or word |
| Descriptions and relations | none | a description (Settings' row descriptions), labelled-by (a switch named by its row's title), controls (a toggle and its sidebar) |
| Live regions | none | banners, the Undo toast, the screenshot card, "Not responding" |
| Bounds | rectangle in logical pixels | enough (window-relative); `set_root_window_bounds` does nothing on Wayland |
| Window state | the app knows xdg `activated` and keyboard enter | call `update_window_focus_state` from them, per surface |

### 2.4 One tree per what

- **A toplevel window:** one `Adapter`, root role Window (Dialog for the file dialog and
  every modal window), named by its title.
- **Popups and popovers** (menus, dropdowns, quick settings, the calendar): drawn on
  their own surfaces but part of the parent's tree as a subtree, so Orca hears "menu"
  inside the app it came from.
- **Layer surfaces** (each dock, the launcher, banners, the screenshot tool, the window
  and workspace switcher panels): one `Adapter` each in sash-shell (one process, so one
  bus thread). The wallpaper and desktop items: the desktop is one Adapter (a grid of
  items) while `desktop.icons` is on.
- **The lock screen:** one Adapter per lock surface, exposing only what it shows: the
  clock and date, the notification counts (app name and count, never text, as drawn),
  the media card, the power buttons, the password field as `PasswordInput` whose value
  is the bullets already drawn (one per character), never the text. Monitors without the
  field expose only the clock. (Questions 5 and 6.)
- **The greeter:** the same shape as the lock screen; but see 3.4.
- **Text from apps** (titles, notification summaries, file names, tray labels) is
  `ClientText` today and must be handed to AccessKit as a `String`: a deliberate,
  named accessor in sash-text used only by the adapter, never `Debug` or `Display`, and
  the accessibility code logs nothing (the leak tests extended over it). Putting client
  text on the a11y bus is the point of a screen reader; logging it stays forbidden.

### 2.5 What the a11y bus exposes, and to whom

While `IsEnabled` is true, any unsandboxed process of the user can connect to the a11y
bus, read every app's tree and call `DoAction` on any control. Flatpak apps get a
filtered proxy that only lets them register themselves
([flatpak `common/flatpak-run.c`, `flatpak_run_add_a11y_dbus_args`](https://github.com/flatpak/flatpak/blob/main/common/flatpak-run.c)).
GNOME and KDE accept this. For Sash it means:

- Reading: whatever Sash shows becomes readable by other user processes while a screen
  reader runs (notification text, file names in Files, the polkit dialog's message). The
  same processes can already read most of it from disk; the new part is what exists
  only on screen.
- Acting: a process could press "Allow" in a portal consent dialog (Screenshot, Access,
  ScreenCast's picker, camera/location/microphone) through `DoAction`, bypassing the
  "a person chose" rule those dialogs exist for. Orca users press Enter or Space, which
  arrive as real keys through sash-wm, so refusing AT-SPI actions on **consent
  controls** costs them nothing. The polkit dialog needs a password anyway.
  Recommended: consent controls (Allow, Share, Grant, the lock screen's power buttons)
  are announced but ignore AT-SPI actions; keyboard and pointer work as today.
  (Question 7.)
- Sash's own apps expose nothing while no screen reader runs (AccessKit idles); GTK 4
  apps register on the a11y bus whenever it exists (their behaviour, not Sash's).

## 3. The compositor side

### 3.1 What sash-wm needs

1. **The key path** for Orca (1.2): watching (every key) and grabs (withheld keys,
   modifier rules), decided **synchronously** in sash-wm's key handler, which must know
   whether to withhold a key before it reaches a client or a keybind.
2. **Starting the screen reader:** `/usr/bin/orca` on a fixed list (root-owned, like the
   recovery terminal: started unprivileged with the clean environment), from a keybind
   and at login when wanted; restarted with a backoff and a cap if it dies while wanted;
   stopped (by its recorded pid) when turned off.
3. Nothing for focus announcements (1.4). Later, optionally: `PointerLocator`, and short
   announcements of things only sash-wm knows (workspace switched, window moved to
   another display), relayed to the shell, which speaks them through a live region.

### 3.2 Where the key monitor lives (sash-wm never connects to D-Bus)

| Option | How | For | Against |
|---|---|---|---|
| **A. The shell serves it** (recommended) | sash-shell owns `org.freedesktop.a11y.Manager` on the session bus; it mirrors each caller's watch and grab set to sash-wm through new shell-only `sash_shell_v1` requests; sash-wm decides per key and sends the key events for the verified screen reader to the shell in a new event; the shell re-emits `KeyEvent` to that caller only | keeps "sash-wm never connects to D-Bus"; the shell is already the most trusted client (lock screen, PAM, polkit agent); grab decisions stay synchronous in sash-wm | the shell sees every key while a screen reader watches (it already sees the password it checks); one more hop (a few hundred µs, measured when built); a shell restart drops the grabs until Orca re-registers (libatspi re-calls on name owner change: to verify) |
| B. sash-wm serves it | sash-wm gets zbus and a D-Bus thread | one hop less; what niri does | breaks a standing rule (D-Bus out of the compositor); a D-Bus parser in the process that holds DRM and input |
| C. A Wayland protocol to Orca | like COSMIC | no D-Bus in the path | Orca does not speak it; a fork or a helper would be needed |

### 3.3 Who gets the keys (the keylogger question)

`WatchKeyboard` is a keylogger by design. GNOME gives it to whoever owns a well-known
name first; niri to anyone. Sash's trust rule is that privilege comes from what Sash
itself started, never from a name or a pid alone. Proposed:

- Only a screen reader **Sash started** (2. in 3.1) gets keys. sash-wm, which spawned
  it, gives the shell its pidfd (a new event). The shell asks the bus for the caller's
  `GetConnectionCredentials`; dbus 1.16 (trixie 1.16.6) returns `ProcessFD` on Linux
  ([dbus NEWS](https://sources.debian.org/src/dbus/1.16.2-2/NEWS/)); the two pidfds
  must name the same process (same pidfs inode; trixie's kernel 6.12 has pidfs). Any
  other caller gets `org.freedesktop.DBus.Error.AccessDenied` and nothing is sent to it.
  A screen reader started by hand from a terminal therefore gets no keys (known limit;
  it still reads trees and focus).
- sash-wm forwards nothing unless the shell has a verified screen reader registered with
  a watch or a grab; with none, the key path is one branch per key.
- **While locked, or while a first-party password field has focus** (the lock screen,
  the polkit dialog, the greeter, Settings' Wi-Fi password): printable keys are not
  forwarded (only modifiers and non-printing keys: Tab, arrows, Enter, Escape, Backspace,
  function keys); Orca still navigates and hears the field's bullets through AT-SPI.
  The shell tells sash-wm "secure input on/off" for its own fields (Settings' through
  its own request). Third-party password fields (a browser) are not covered (known
  limit; GNOME covers none). (Question 4.)
- Never recorded: the debug recorder records no a11y key event and no grab set
  (counts only), the logs no keysym.
- Key order in sash-wm: the VT switch (the session layer) and quit and the recovery keys
  first; then the screen reader's grabs; then Sash's keybinds; then the client. So
  Orca's commands never trigger a Sash keybind, and nothing can trap the user.

### 3.4 The lock screen and the login screen

- **Lock screen:** a blind user must be able to unlock. With 2.4's tree, 3.3's lock rule
  and Orca running in the session, Tab moves between the field and the power buttons and
  Orca speaks them. The screen reader keybind must work while locked (today every
  keybind but the VT switch is off; question 3), so a user whose Orca died can start it
  again. Orca keeps running while locked, and other apps' AT-SPI events still reach it;
  Orca speaks the focused window's events, which while locked is the lock screen.
- **Login screen:** sash-greeter runs as sash-dm's user with no session bus, no audio
  session and no Orca. Making it speak needs a session bus and at-spi for that user,
  speech-dispatcher and an audio path (PipeWire for the greeter user, as GDM does), and
  Orca's settings for a user with no home: its own investigation (step A5). Until then
  the greeter is not accessible (known limit).

## 4. Third-party apps

Nothing from Sash beyond the bus and the key path:

- GTK 4 exposes AT-SPI itself; GTK 3 through `libatk-adaptor` (from at-spi2-core,
  pulled in by GTK 3); Qt 5 and 6 when `IsEnabled` is true or with
  `QT_LINUX_ACCESSIBILITY_ALWAYS_ON=1`; Firefox and Chromium-based apps build their trees
  when an assistive technology is present (Chromium also on
  `--force-renderer-accessibility`). Electron's behaviour to be checked on hardware.
- Sash's launch environment (sash-ui/src/apps.rs) keeps `XDG_RUNTIME_DIR` and puts
  `DBUS_SESSION_BUS_ADDRESS` back; it sets none of `NO_AT_BRIDGE`, `GTK_A11Y` or
  `AT_SPI_BUS_ADDRESS`, and should stay that way (a test can prove it).
- `IsEnabled`: Orca turns it on when it starts (`set_accessibility(True)` through
  GSettings `toolkit-accessibility`, which at-spi-bus-launcher follows;
  [orca.py](https://sources.debian.org/src/orca/48.1-1+deb13u2/src/orca/orca.py),
  [at-spi-bus-launcher.c](https://sources.debian.org/src/at-spi2-core/2.56.2-1+deb13u2/bus/at-spi-bus-launcher.c)).
  That needs a GSettings backend that writes through (dconf); with GSettings' memory
  backend the bus launcher would not hear it. If step A1 shows that on trixie, the shell
  sets `org.a11y.Status.ScreenReaderEnabled` itself when it starts Orca (the bus launcher
  then also writes the GSettings keys: a side effect in the user's dconf that is
  at-spi's, as on GNOME).
- X11 apps through Xwayland: AT-SPI is D-Bus, so their trees work; their keys pass
  through sash-wm like any other, so the key path covers them.
- Flatpak apps: through flatpak's filtered a11y proxy, nothing to do.

## 5. Debian trixie packages

| Package | Version | Role | Who installs |
|---|---|---|---|
| at-spi2-core | 2.56.2 | the bus launcher, the registry, `org.a11y.Bus` service file, libatspi, libatk-adaptor | already pulled in by GTK; the .deb would Depend on it |
| orca | 48.1 | the screen reader; pulls speech-dispatcher, python3-speechd, python3-gi, gir1.2-atspi-2.0, python3-brlapi, python3-louis | the user (`apt install orca`); the .deb would Recommend it |
| speech-dispatcher, speech-dispatcher-espeak-ng, espeak-ng | 0.12.0, 1.52.0 | speech | pulled in by orca |
| brltty | 6.7 | braille displays | optional (Orca suggests it) |
| dconf-gsettings-backend | 0.40 | GSettings that writes through (4.) | usually already installed with GTK apps |

Tests need only `dbus-daemon` (already used by sash-shell's `test_bus.rs`); the VM guest
gets `orca` by apt for a by-ear check (when VM tests come back).

## 6. Milestone plan

Each step: a report and a STOP; tests never reach the owner's buses (private
`dbus-daemon`s as sash-shell's test_bus.rs does, `DBUS_SESSION_BUS_ADDRESS` pointed at a
bus that does not exist everywhere else); standard checks.

**A1. sash-ui's adapter; Settings and the launcher read by Orca with the keyboard.**
- sash-ui: `accesskit_unix` in the runtime only (`app.rs`; never in `Ui`-level tests),
  one Adapter per window or layer surface, popups as subtrees, the calloop channel for
  activation and actions, `update_window_focus_state` from activation and keyboard
  enter; stable node identity (2.3); the roles, states and actions Settings and the
  launcher use (Window, Heading, List/ListItem, ComboBox with expanded, Switch, Slider
  with Increment/Decrement and value text, Button, the search field's value with the
  caret at the end, the results as a list, the footer); descriptions on Settings rows;
  updates only for what changed (damage-like dirty set).
- Tests: a stand-in AT-SPI reader (test-only; `atspi-proxies` is already in the new
  list) on a private session bus with a stand-in `org.a11y.Bus` and `org.a11y.Status`:
  nothing is registered while `IsEnabled` is false and no update is built; on true,
  every page of Settings has every control with a role and name, its states, and
  `DoAction` works; Tab moves focus and the reader sees the focus event; a rebuilt
  page keeps its ids; client text reaches the bus but no log (leak test); one process
  per test (the global context). Measured: binary size per app, RSS and thread count
  idle with no screen reader, the update cost of a Settings page.
- Excluded: Orca's own commands (the key path), the dock, menus, text caret movement,
  other apps, the lock screen, the greeter.

**A2. The key path and starting Orca.**
- sash-wm: the screen reader on the fixed list, the keybind (proposed Super+Alt+S, as
  GNOME; a nested chord proposed with it), the setting (question 2), restart with backoff
  and cap; the watch/grab mirror, the double-press modifier rule, the key order of 3.3,
  the lock and secure-input rules; `sash_shell_v1` gains the requests and events.
- sash-shell: `org.freedesktop.a11y.Manager` with `KeyboardMonitor`, the pidfd check,
  taken without replacing another owner (as the notification server does).
- Tests: a stand-in screen reader on a private bus: refused unless it is the process
  sash-wm started; watch sees keys and they still reach the client; grabs withhold them
  and keybinds do not fire; a grabbed modifier alone is swallowed, twice within the delay
  passes; nothing printable while locked or in secure input; the shell restarting drops
  grabs; no key or grab in the recorder or logs; nothing at all forwarded with no screen
  reader. A by-ear check on hardware by the owner (Orca speaks, Insert+H works).
- Excluded: PointerLocator, the greeter.

**A3. The rest of the shell.** Each dock (apps with running state, the tray, workspace
chips, the clock), menus (dock, tray, launcher), quick settings and the calendar, the
window and workspace switchers (their panels; the live previews are pictures, named by
title), notifications as live regions, the screenshot tool and card, the consent dialogs
(question 7), the polkit dialog, the desktop items, the lock screen (2.4), Settings'
remaining pages. Tests as A1 per surface, plus the lock screen's tree (no password text,
no notification text, actions refused).

**A4. Text and the other apps.** Text runs, caret and selection for every text field
(sash-text's positions), Files (lists, grid, tabs, path bar), the file dialog, Software
(progress, links), Calculator, Gallery, System monitor (a table), Text Editor (runs for
the visible lines plus a margin, the document as a multiline text: to be designed;
right-to-left stays the known limit).

**A5. The login screen** (own investigation first: bus, audio and Orca for the greeter
user).

**Later:** PointerLocator (mouse review, Orca 49 and later), compositor announcements,
other accessibility settings (large text, high contrast, reduced motion: each its own
question, none proposed here).

**docs/v1.md gate**, proposed wording: "Orca (trixie's) reads and operates the shell,
Settings and the lock screen by keyboard alone: every control has a role, a name and its
state, focus is followed, Orca's own commands work, and the screen can be unlocked with
it." (A1 to A3.)

## 7. Risks

- **The keylogger.** Any key path is one; 3.3 limits it to the process Sash started and
  to non-secret keys while locked. The shell sees keys while a screen reader runs.
- **The a11y bus is open to unsandboxed processes** (2.5): reading what is on screen,
  pressing buttons; consent controls refuse AT-SPI actions.
- **Stable identity** is the largest sash-ui change: without it Orca is noisy and loses
  its place on every page rebuild.
- **Cost in every process:** one thread and one session-bus connection in every sash-ui
  process (each app window is a process), even with no screen reader. Measured in A1; if
  it matters, sash-ui creates the adapter only when the screen reader setting is on
  (then other assistive tools, such as Accerciser, see Sash's apps only with it on).
- **Orca on a non-GNOME desktop** works (KDE, niri users) but is mostly tested on GNOME;
  the double-press modifier and Caps Lock behaviour need the owner's ears on hardware.
- **Upstream churn:** `org.freedesktop.a11y.*` is young (GNOME 48, 2025) and not a
  freedesktop standard document; niri and KWin follow mutter's XML.
- **Coordinates:** flat review and anything positional are limited on Wayland for every
  app.

## 8. Questions for the owner

1. **Build it, with AccessKit**: approve `accesskit_unix` 0.24.2 (async-io) and its 17
   new crates (2.1), in sash-ui, so every sash-ui app connects to the session bus for
   accessibility? Recommended: **yes**.
2. **A setting** to start the screen reader at login: `accessibility.screen_reader`
   (on, off; default off), on the closed list, a switch on a new Settings > Accessibility
   page, also toggled by the keybind? Without it the keybind must be pressed at every
   login. Recommended: **yes, add it**.
3. **The keybind** Super+Alt+S (GNOME's) starts and stops the screen reader, and works
   while locked (an exception to "every keybind is off except the VT switch")?
   Recommended: **yes, both**.
4. **The key path**: the shell serves `org.freedesktop.a11y.KeyboardMonitor` (option A),
   only to the screen reader sash-wm started (pidfd check), no printable keys while
   locked or in a first-party password field? Recommended: **yes**.
5. **The lock screen** is accessible (2.4), its password field announced as a password
   with bullets only? Recommended: **yes**.
6. **The other monitors' lock clocks** expose only the clock and date? Recommended:
   **yes**.
7. **Consent controls** (portal Allow and Share, the lock screen's power buttons) refuse
   AT-SPI actions, keyboard and pointer only? Recommended: **yes**.
8. **The login screen**: a known limit until its own investigation after A3?
   Recommended: **yes**.
9. **The v1 gate**: replace the candidate line with 6.'s wording? Recommended: **yes**.

## What would change in CLAUDE.md (the owner's wording to decide)

- "Shell and sash-ui (M17)", Accessibility: "The AccessKit adapter is a known limit,
  decided before the Settings app" becomes the approval of accesskit_unix (async-io,
  the zbus already pinned), one adapter per window or layer surface, popups as subtrees,
  nothing built or sent while no assistive technology listens.
- "Wallpapers and D-Bus": "Only sash-shell and sash-settings connect" gains: every
  sash-ui app connects to the session bus through AccessKit for accessibility only
  (Files already connects for UDisks2); sash-wm still never does.
- "Session lock and lock screen": "Every keybind is off except the VT switch" gains the
  screen reader keybind; the lock screen's accessible tree (no password text, no
  notification text, actions refused on its power buttons).
- "Trust and spawning": the fixed list gains /usr/bin/orca (unprivileged, like the
  recovery terminal); the key monitor's trust rule (only the screen reader sash-wm
  started, proven by its pidfd).
- "Settings and configuration": `accessibility.screen_reader` if question 2 is yes.
- "Debug recording": no a11y key events or grab sets are recorded.
- "Login screen": the greeter is not accessible (known limit) until A5.
- docs/v1.md: the gate's wording.

## Sources

- mutter, `src/backends/meta-a11y-manager.c` and `meta-dbus-access-checker.c` (51.0, read
  in Debian's sources): https://sources.debian.org/src/mutter/51.0-3/src/backends/
- mutter#2078 "Need API for screen reader to monitor/grab keys":
  https://gitlab.gnome.org/GNOME/mutter/-/issues/2078 ; mutter#3212 "Handling Orca
  shortcuts in Mutter": https://gitlab.gnome.org/GNOME/mutter/-/issues/3212
- niri, `src/dbus/freedesktop_a11y.rs`:
  https://github.com/YaLTeR/niri/blob/main/src/dbus/freedesktop_a11y.rs
- KDE bugs 506078 and 512189: https://bugs.kde.org/show_bug.cgi?id=506078 ,
  https://bugs.kde.org/show_bug.cgi?id=512189
- at-spi2-core 2.56.2: `atspi/atspi-device.c`, `atspi/atspi-device-a11y-manager.c`,
  `bus/at-spi-bus-launcher.c`: https://sources.debian.org/src/at-spi2-core/2.56.2-1+deb13u2/
- Orca 48.1: `src/orca/orca.py`, `src/orca/input_event_manager.py`:
  https://sources.debian.org/src/orca/48.1-1+deb13u2/src/orca/
- AccessKit: https://github.com/AccessKit/accesskit ; accesskit_unix 0.24.2 source
  (`src/context.rs`, `src/adapter.rs`): https://docs.rs/crate/accesskit_unix/0.24.2/source/ ;
  crates.io metadata: https://crates.io/crates/accesskit_unix
- atspi crates (Odilia): https://github.com/odilia-app/atspi
- COSMIC `cosmic-atspi-v1`: https://wayland.app/protocols/cosmic-atspi-unstable-v1
- libei and accessibility: https://gitlab.freedesktop.org/libinput/libei/-/issues/34
- Newton: https://blogs.gnome.org/a11y/2024/06/ , https://lwn.net/Articles/971541/
- GTK accessibility, Wayland and Flatpak: https://wiki.gnome.org/Projects/GTK/Accessibility
- flatpak's a11y bus proxy: https://github.com/flatpak/flatpak/blob/main/common/flatpak-run.c
- dbus 1.16 NEWS (ProcessFD): https://sources.debian.org/src/dbus/1.16.2-2/NEWS/
- Debian trixie packages: https://packages.debian.org/trixie/orca ,
  https://packages.debian.org/trixie/at-spi2-core
- RHEL-65520 (Orca and GTK 4 keys on Wayland): https://issues.redhat.com/browse/RHEL-65520
- docs/m16-investigation.md (B1, the first AccessKit measurement), docs/dbus-investigation.md
