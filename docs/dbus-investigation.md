# D-Bus investigation (owner, 2026-12-12): investigate and propose; no code

The owner's answer to the mockups (docs/plan.md, "Panels from the mockups"): Wi-Fi,
Bluetooth, volume, the microphone and brightness in quick settings, and the Network,
Bluetooth, Sound, Notifications, Users, Storage and Updates pages of Settings, stay
unavailable until a D-Bus investigation (crates, licences) is reported and approved.
This is that report. Nothing was added to the repository's crates; the measurements
come from throwaway crates outside the repository (release builds, this machine, the
pinned toolchain 1.99). On the host only the system bus's service names were listed
and the installed policy files read: no property of any network, device or account
was read, nothing was switched, and no SSID, device name or address is written here.

## 1. What each feature talks to

Trixie versions read from packages.debian.org/trixie (2026-12-12). The host is Arch
(CachyOS) with newer versions; its policy files are the upstream defaults and are
quoted as such, to be confirmed on trixie in the VM.

| Feature | Service | Trixie | Bus | D-Bus? |
|---|---|---|---|---|
| Wi-Fi on/off, networks, connect | NetworkManager | network-manager 1.52.1-1 | system | yes |
| Bluetooth on/off, devices | BlueZ | bluez 5.82-1.1 | system | yes |
| Volume, mute, microphone | PipeWire + WirePlumber | pipewire 1.4.2-1, wireplumber 0.5.8-2 | none (PipeWire's own socket) | **no** |
| Brightness (laptop panels) | systemd-logind `Session.SetBrightness` | systemd 257 | system | yes |
| Notifications (for Do not disturb) | Sash would *be* the server: `org.freedesktop.Notifications` | (none) | session | yes, as a service |
| Users page | accountsservice | 23.13.9-7 | system | yes |
| Storage page | `statvfs` on the mounts; UDisks2 only for drives | udisks2 2.10.1 | (none needed) | **not needed** |
| Updates page | PackageKit | packagekit 1.3.1 | system | yes |
| Date and time settings | systemd-timedated | systemd 257 | system | yes |
| Screen reader (AccessKit, STATUS item 3) | AT-SPI | at-spi2-core 2.56.2 | the a11y bus | yes |

Other packages in trixie: libdbus-1-3 1.16.6 (the C library, on every systemd
system), dbus-broker 37, upower 1.90.9. `/usr/bin/wpctl` is in the wireplumber package.

On this machine, NetworkManager, BlueZ, logind, UPower and UDisks2 are on the system
bus; accountsservice, timedated and hostnamed can be started on demand; PackageKit
is absent. There is no backlight device (`/sys/class/backlight` is empty): a desktop
monitor's brightness is not reachable this way (section 4).

## 2. The D-Bus library

| | zbus 6.6.0 | zbus 5.19 | dbus (dbus-rs) 0.9.12 |
|---|---|---|---|
| What it is | pure Rust, async (`zbus::block_on` for sync code) | pure Rust, async plus a blocking API | binding to the C libdbus |
| Licence | MIT; every crate MIT and/or Apache-2.0 (one also Unicode-3.0) | same | Apache-2.0/MIT; links libdbus (AFL-2.1 OR GPL-2.0+, a system library) |
| MSRV | 1.89 | (builds on 1.99) | not stated (builds on 1.99) |
| Crates (client only) | 28 (about 14 new to Sash, plus syn 3, a second major) | 64 | 3 (dbus, libdbus-sys, libc) |
| Added to a stripped binary | about 1.56 MB | about 2.28 MB | about 79 KB, plus the system's libdbus |
| Runtime | its own zruntime: a helper thread, or the caller inside `block_on` | async-io, async-executor, polling | none (blocking calls, or its own loop) |
| Build needs | nothing | nothing | libdbus-1-dev (trixie), pkg-config |
| Who parses bus messages | Rust | Rust | C (the reference implementation, patched by Debian) |
| AccessKit 0.24 (screen reader) | different major: a second stack | **the same** (accesskit_unix uses zbus 5.19, async-io) | a second stack |

Measured with a probe listing the names on the system bus: connection plus the first
call took 0.2 to 0.4 ms with each library. An empty program is 339 856 bytes stripped.
The licences come from `cargo tree --format '{p} {l}'`, because cargo deny is not
installed here. All of them are on deny.toml's allow list.

**Recommendation: zbus 5.19** with default features off, then `async-io` and
`blocking-api` (the service side added only when the notification server comes). It
is the heaviest of the three. But the screen reader is a candidate v1 gate, and
AccessKit brings zbus 5 anyway, so the desktop would have one D-Bus stack rather than
two. Bus messages are parsed in Rust, and nothing is needed at build time. If the
owner decides against AccessKit, zbus 6 is the lighter pure-Rust choice. dbus-rs is
much the smallest, but it is a C dependency on the path that reads messages from
system services.

## 3. Who talks D-Bus, and the trust rules (proposal)

- **sash-wm never connects to D-Bus**, keeping the compositor's dependency tree and
  attack surface as they are. Only sash-shell (quick settings, later the notification
  server) and sash-settings (its pages) do.
- **One D-Bus thread per process.** The UI thread never waits on the bus: requests go
  to the thread, and replies and signals come back through a calloop channel, so the
  rule that an idle desktop draws 0 frames holds (a signal redraws only if what is
  shown changed). Every call has a timeout (a constant, proposed at 2 s); a service
  that is missing or times out shows "unavailable", as today.
- **Whom to believe.** On the system bus, only root services can own the names used
  here (the bus policy enforces this), so a reply from `org.freedesktop.NetworkManager`
  is from NetworkManager. On the session bus any app can own any name, so everything
  from it is untrusted.
- **Untrusted text.** SSIDs (bytes, not always UTF-8), Bluetooth device names and
  aliases, account names and notification text become sash-text's client text. It is
  never logged, recorded, put in a debug bundle or put in a screenshot, and the leak
  test is extended to cover it. Hardware addresses are not shown and not logged.
- **Limits** (constants, proposed with the build): networks and devices shown (for
  example 64), the length of a name, the number of notifications kept, and signals
  per second handled (the rest coalesced).

## 4. Feature by feature: the smallest useful version

### Wi-Fi (NetworkManager 1.52)

- **Smallest useful version:** Wi-Fi on and off; the current network; the visible
  networks with their strength and security; connecting to a saved network;
  connecting to a new WPA2/WPA3-Personal network with a password; disconnecting.
- **Permissions** (polkit defaults in NetworkManager's policy file, upstream; to be
  confirmed on trixie):

  | Action | Who may, by default |
  |---|---|
  | `enable-disable-wifi` (on/off) | the active local session |
  | `wifi.scan` | the active local session |
  | `network-control` (connect, disconnect) | the active local session |
  | `settings.modify.own` (save a connection for this user only) | the active local session |
  | `settings.modify.system` (save a connection for everyone) | administrator authentication |

  So a new network must be saved as **this user's** connection, which needs no
  password prompt. Saving it for all users would need a polkit authentication agent,
  which Sash does not have (section 5). Where NetworkManager keeps the Wi-Fi password
  for a user-only connection, and whether it then asks a secret agent, is to be
  checked in the VM before building.
- **New UI:** a password field (sash-ui's text field already exists) and a network
  list in quick settings and on the Network page.
- **Out of scope:** WPA-Enterprise (802.1X) networks, captive portals, VPNs, wired
  settings, and hidden networks (maybe later).

### Bluetooth (BlueZ 5.82)

- **Smallest useful version:** Bluetooth on and off (`Adapter1.Powered`); the paired
  devices, with connect and disconnect (`Device1.Connect`).
- **Permissions:** BlueZ's bus policy lets any local user send messages to
  `org.bluez` (upstream `bluetooth.conf`, `context="default"`; to be confirmed on
  trixie).
- **Pairing a new device** needs an agent (`org.bluez.Agent1`): Sash has to serve
  that object and show a confirm-or-passkey dialog. That is the service side of the
  library, and a dialog, so it is proposed as a step of its own.
- **Untrusted:** device names (anyone nearby can choose one).

### Volume and microphone: not D-Bus

- PipeWire is not on D-Bus; WirePlumber manages the default output and input. The
  options are:

  | Option | New crates | Build needs | Notes |
  |---|---|---|---|
  | **`/usr/bin/wpctl`** (wireplumber), by absolute path like systemd-inhibit | none | none | `get-volume`, `set-volume`, `set-mute` on `@DEFAULT_AUDIO_SINK@` and `@DEFAULT_AUDIO_SOURCE@`; read when quick settings opens; changes made elsewhere are not seen while it is open (it could poll while open) |
  | pipewire-rs 0.10 (MIT) | several | libpipewire-0.3-dev, clang (bindgen) | live updates; a C library on the path |
  | libpulse-binding 2.30 through pipewire-pulse | several | libpulse-dev | libpulse itself is LGPL-2.1+ (dynamically linked); a compatibility layer |

- **Recommendation:** wpctl first. It is no new crate, works the same way as Keep
  awake, and is enough for a volume slider, a mute button and a microphone button.
  The trixie path is `/usr/bin/wpctl` (on this Arch host it is `/usr/sbin`).

### Brightness

- logind's `Session.SetBrightness("backlight", device, value)` sets a panel's
  brightness for the user's own active session without polkit (the method exists on
  the host's systemd). The current value and the maximum are world-readable in
  `/sys/class/backlight/<device>/`.
- **This covers laptop panels only.** External monitors (this machine's) are adjusted
  over DDC/CI on i2c, which needs a different design and permissions on
  `/dev/i2c-*`. Not proposed. On a desktop, brightness stays unavailable.

### Notifications and Do not disturb

- For Do not disturb to mean anything, Sash has to be the notification server: own
  `org.freedesktop.Notifications` on the session bus, show the popups, and keep a
  list. All of the content is untrusted: text, markup (refused or reduced to plain
  text), icons (the existing icon checks) and actions.
- This is a feature with its own design, which the mockups do not draw. A separate
  investigation is proposed before building it.

### The Settings pages

| Page | Proposal |
|---|---|
| Network | with the Wi-Fi step |
| Bluetooth | with the Bluetooth step |
| Sound | with wpctl: output and input volume, mute; the device list later |
| Notifications | with the notification server |
| Users | accountsservice: the user's own full name and picture only (allowed for oneself by default); no password changes, no other users |
| Storage | **no D-Bus:** used and free space of the mounted filesystems, from `statvfs` |
| Updates | stays unavailable: installing updates needs administrator authentication (section 5) |
| Date and time (calendar link) | stays unavailable: setting the time zone needs authentication |

## 5. What blocks more: a polkit authentication agent

Saving a network for all users, installing updates and changing the time zone all
need administrator authentication. Polkit asks the session's authentication agent,
a program that shows a password dialog and talks to polkit. Sash has none. Building
one means a privileged UI that collects the user's password, which needs a trust
investigation of its own. It is not proposed now: the smallest useful versions above
avoid every action that needs it.

## 6. Tests

- A private bus for tests: a `dbus-daemon` started in a temporary directory, with
  stand-in services written for the tests (test builds only, never in a release
  binary; tools/check-release.sh proves it). Each feature is tested against its
  stand-in: replies, a missing service, a timeout, and signals arriving in bursts.
- Hostile input: invalid UTF-8 SSIDs, oversized names, a flood of devices or
  notifications. The leak test covers SSIDs, device names and notification text.
- In the VM (trixie, apt in the guest, sizes stated first): network-manager with a
  wired connection and no real Wi-Fi (so the unavailable path is checked), bluez (no
  adapter: the unavailable path), pipewire and wireplumber with a null sink (volume
  and mute end to end). Real Wi-Fi and Bluetooth are only tried on the owner's
  hardware.
- The host's own networks and devices are never read by a test.

## 7. Proposed steps (each with a report and a STOP)

1. **B1, the plumbing, volume and brightness:** the library (as decided), the D-Bus
   thread and channel in sash-shell and sash-settings (where the shared code lives
   is section 8, question 4), the test bus, limits and untrusted text; volume, mute
   and the microphone through wpctl; brightness through logind where a backlight
   exists; the Sound page.
2. **B2, Wi-Fi:** on and off, the network list, connect, disconnect, a new WPA2/3
   Personal network saved for this user; the Network page.
3. **B3, Bluetooth:** on and off, paired devices, connect and disconnect; the
   Bluetooth page. Pairing (the agent) is a later step.
4. **B4, notifications:** an investigation first (section 4); then the server, the
   popups, Do not disturb and the Notifications page.
5. **Later:** Users (accountsservice), Storage (statvfs, which could come with B1),
   AccessKit on the same zbus, Bluetooth pairing, and the polkit agent investigation.

## 8. Decisions for the owner

1. The library: zbus 5.19 (recommended: one stack with AccessKit), zbus 6.6, or
   dbus-rs.
2. Volume through `/usr/bin/wpctl` (no new crate), or a PipeWire binding.
3. Whether only sash-shell and sash-settings may connect to D-Bus, never sash-wm.
4. Where the shared D-Bus code lives: the rules forbid a new crate without asking.
   Options: a module in sash-shell's library that sash-settings depends on, or a
   new crate (a name for the owner, for example sash-system).
5. New Wi-Fi networks are saved for this user only (no password prompt), not for all
   users.
6. Which comes first: B1 as proposed, or Wi-Fi first.
