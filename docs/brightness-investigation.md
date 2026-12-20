# Brightness of external monitors: investigation

Owner-approved investigation (2026-12-20): how Sash can set the brightness of external
desktop monitors. No product code. Facts about the host were read from /sys, /proc,
`lsmod`, `modinfo` and installed files only: no sudo, no module loaded, no /dev node
opened, no monitor setting changed. Monitor model names read from EDID are client text
and are not written here.

## Summary

- **Recommendation:** DDC/CI (VESA's Display Data Channel Command Interface) over
  `/dev/i2c-N`, set by **sash-shell only**. Each monitor gets its own worker thread.
  The protocol is our own small code (about 300 lines), built on `nix`'s ioctl support,
  which is already a dependency. No new crate.
- **Access:** load `i2c-dev`, and add one udev rule that gives the logged-in seat user
  (`uaccess`) access only to the i2c buses of display controllers (PCI class `0x03*`).
  That is the narrowest option. It is the first line of ddcutil's own rule file. A
  group, or a rule for every i2c bus, would also open the memory modules' SPD bus on
  this machine.
- **Fallback:** for a monitor with no DDC/CI, sash-wm dims through the CRTC gamma ramp
  that night light already uses. This is honest software dimming: whites get darker,
  blacks stay at the panel's black level, and the backlight is unchanged.
- **UI:** quick settings' brightness bar acts on the display of the dock it opened
  from. With several dimmable displays, an arrow beside the bar lists the others.
  Settings > Displays gets a Brightness slider per display. A dragged slider sends the
  latest value only, with at most one write in flight per monitor.
- **Steps:** B1 plumbing, the stand-in monitor and tests; B2 UI; B3 gamma fallback.
  The owner decides the udev rule, the new keys, and whether B3 is wanted at all.

## What this machine has (read 2026-12-20)

| Item | Found |
| --- | --- |
| GPUs | card1: NVIDIA `10DE:2786`, driver `nvidia` (the **open** kernel module, 620.85.02). card2: AMD iGPU `1002:164E`, `amdgpu` |
| Monitor | one, 3440x1440, on `card1-HDMI-A-1` (connected). EDID 256 bytes, world-readable in sysfs |
| `/sys/class/backlight` | empty |
| `ddc` symlinks | **none on the NVIDIA connectors**. AMD's have them: `card2-HDMI-A-2/ddc -> i2c-6`, `card2-DP-4/ddc -> i2c-7` (plus the DP AUX bus `i2c-10` as a child of the connector), and so on |
| i2c adapters (in `/sys/bus/i2c/devices`, present without i2c-dev) | `i2c-0`..`i2c-5`: "NVIDIA i2c adapter 1..6 at 1:00.0", children of the NVIDIA PCI device, not of any connector. `i2c-6`..`9`: "AMDGPU DM i2c hw bus 0..3". `i2c-10`..`12`: "AMDGPU DM aux hw bus 1..3" (under the DP connectors). `i2c-13`..`15`: **SMBus PIIX4**, with `13-0051` and `13-0053` bound to `spd5118` (the DDR5 modules' SPD hubs) |
| PCI classes | NVIDIA and AMD GPUs `0x030000` (display). PIIX4 SMBus `0x0c0500` |
| i2c-dev | not loaded and not built in. It is a module: `/lib/modules/7.3.9-1-cachyos-eac/kernel/drivers/i2c/i2c-dev.ko.zst` (in-tree, GPL) |
| `/dev/i2c-*` | none |
| `i2c` group | does not exist. The user is in `user` and `wheel` |
| udev rules about i2c-dev | none installed (ddcutil and i2c-tools are not installed) |
| `/proc/driver/nvidia/params` | `RegistryDwords: ""` (no i2c workaround set) |

What follows from this:

- The NVIDIA driver (proprietary and open alike) does not link connectors to i2c buses.
  The bus for `HDMI-A-1` can only be found by reading the EDID over each NVIDIA bus and
  comparing it with `/sys/class/drm/card1-HDMI-A-1/edid`. This can't be done here
  without `/dev/i2c-*`, so which of `i2c-0`..`5` is the HDMI port is unknown today.
- DRM connector names are numbered per connector type across all GPUs (card2's ports
  are DP-4..6 and HDMI-A-2). So a name like `HDMI-A-1` identifies one connector on the
  machine, and it is exactly what sash-wm already calls the output.

## 1. DDC/CI over /dev/i2c-N

### The protocol

Sources: VESA DDC/CI standard 1.1 (2004) and MCCS (Monitor Control Command Set) 2.2a /
3.0 (VESA, members only; the parts below are quoted the same way in ddcutil's sources
and docs, in the Linux `ddcci-driver-linux` and in the public MCCS summaries).

- The monitor answers on I2C slave address **0x37** (8-bit 0x6E write / 0x6F read).
  The host calls itself **0x51**. EDID is at **0x50** (E-DDC segment pointer at 0x30;
  only block 0 is needed here).
- A host-to-monitor message: `0x51`, `0x80 | n` (n = the bytes that follow, without the
  checksum), the n bytes, a checksum. The checksum is the XOR of every byte, **starting
  from the destination address 0x6E**. A monitor-to-host message starts with the
  monitor's address byte `0x6E`; its checksum is the XOR starting from **0x50** (the
  "virtual host address").
- **Get VCP Feature** (opcode 0x01) of VCP code **0x10 (Luminance, "brightness")**:
  write `51 82 01 10 AC` (0xAC = 6E^51^82^01^10). Wait **40 ms**. Read 11 bytes:
  `6E 88 02 rc 10 tt MH ML SH SL ck`. Here rc is the result code (0x00 no error, 0x01
  unsupported code), tt is the type (0x00 set parameter), MH:ML is the maximum, SH:SL
  is the current value, and ck = 50^6E^88^…^SL.
- **Set VCP Feature** (opcode 0x03): write `51 84 03 10 VH VL ck` with
  ck = 6E^51^84^03^10^VH^VL (0xA8^VH^VL). There is no reply. Wait **50 ms** before the
  next message.
- **Null message:** `6E 80 BE`. The monitor sends it when it is busy or has no answer.
  It means "try again", not an error.
- **Capabilities** (opcode 0xF3, reply 0xE3): a string such as `(prot(monitor)…vcp(02 10
  12 …))`, read in fragments of up to 32 bytes at offsets, with **50 ms** between
  fragments. A full read takes from about 0.5 s to several seconds, and monitors often
  get the string wrong. **Recommendation: don't read it.** Probe with Get VCP 0x10
  directly. A valid reply with rc 0 and max > 0 is the proof that matters.
- Timing in practice: ddcutil's FAQ says it "spends 90% of its elapsed time in waits
  mandated by the DDC/CI protocol". It offers a sleep multiplier, because some monitors
  work at 0.1× and some poor implementations need more than 1×. Sash keeps the spec's
  40 ms (get) and 50 ms (set) waits as constants. A set is followed by a read-back only
  when the panel asks for the value, never during a drag.
- **Retries (PROPOSAL):** up to 3 tries for a Get, each after a null message, a bad
  checksum or a short read, with a 50 ms pause between tries. A Set is sent once (the
  next value will follow anyway). A whole transaction has a 1 s deadline. 3 failed
  transactions in a row mark the monitor "not answering" until the next hotplug or the
  next time the panel opens.
- Value scale: percent = round(current × 100 / max). Most monitors report max 100, but
  not all of them; KDE once assumed 100 and "only got lucky". Max 0, or rc 0x01, means
  "no brightness control".

### Doing it in Rust

The i2c-dev interface (kernel docs, "Implementing I2C device drivers in userspace",
docs.kernel.org/i2c/dev-interface.html):

- `open("/dev/i2c-N", O_RDWR | O_CLOEXEC)`, then `ioctl(I2C_SLAVE = 0x0703, 0x37)`, then
  plain `write()` and `read()`. `I2C_SLAVE` fails with `EBUSY` when a kernel driver
  holds that address. For example, the out-of-tree `ddcci` driver binds 0x37. In that
  case Sash leaves the bus alone; that driver already makes a `/sys/class/backlight`
  device, which the existing logind path handles. Sash never uses `I2C_SLAVE_FORCE`.
- `I2C_RDWR` (0x0707) does a write and a read in one transaction. ddcutil moved to it
  in 1.3 to avoid EBUSY. Some NVIDIA builds reject it with EINVAL, because i2c-dev sets
  `I2C_M_DMA_SAFE` on every message (ddcutil issue #282; ddcutil now falls back to
  read/write). **Recommendation:** plain read/write. DDC/CI needs the 40 ms pause
  between the write and the read anyway, so a combined transaction gains nothing.
- A NAK comes back as `ENXIO` or `EREMOTEIO`: nobody at 0x37, so DDC/CI is off or not
  supported. `ETIMEDOUT` and `EAGAIN` mean a stuck bus. `EACCES` means no permission,
  which with `uaccess` can also happen briefly after resume (ddcutil's rule file says
  so); the fix is to reopen once.
- Cross-process collisions: a Get is write, 40 ms, read. Another program on the same
  bus in between corrupts the reply. Sash takes `flock(LOCK_EX)` on the open
  `/dev/i2c-N` for each transaction. That is the lock ddcutil 2.x uses for its
  cross-instance locking, so the two don't clash.
- **Crates:** `nix` 0.31 (MIT) is already a dependency of sash-shell. Turning on its
  `ioctl` feature (its `ioctl_write_int_bad!` macro, or `libc::ioctl` through it) and
  `fs` (flock) adds no crate. Alternatives looked at:
  - `i2cdev` (MIT/Apache-2.0, rust-embedded): maintained, but it only replaces about
    40 lines.
  - `ddc`, `ddc-i2c`, `ddc-hi`, `mccs-db` (MIT, arcnmx): the protocol plus a
    capabilities parser and EDID. They are older and pull in `i2c-linux`, `nom` and
    `edid`.
  None is clearly better, so **no new crate.**

### Which bus belongs to which connector

Per connector `C` (a name from sash-wm's `monitors` key), the shell would:

1. Find `/sys/class/drm/card*-C` and read its `status` (it must be `connected`) and
   `edid` (world-readable, with a size cap of 32 KiB).
2. If `…/ddc` is a symlink to an `i2c-N`, use that bus (amdgpu, i915, nouveau). For a
   DP connector whose `ddc` bus does not answer DDC/CI, also try the DP AUX adapter
   that is a child of the connector directory (`card2-DP-4/i2c-10` here).
3. Otherwise (NVIDIA): the candidates are the `i2c-N` adapters whose real path lies
   under the connector's PCI device and not under some other connector's directory.
   Here those are `i2c-0`..`i2c-5`. For each candidate, read EDID block 0 from 0x50:
   write the offset byte 0x00, then read 128 bytes. Compare it with the first 128
   bytes of the sysfs EDID. Exactly one match binds the bus.
   - This is the standard EDID read. The single-byte write only sets the EEPROM's
     address pointer.
   - Disconnected ports NAK at once.
   - About 13 ms per 128 bytes at 100 kHz.
4. Two connected monitors with byte-identical EDIDs (same model, no serial number) can't
   be told apart on NVIDIA. Both then fall back to software dimming. Sash never guesses.
5. Bus numbers change between boots and on hotplug, so the mapping is built on the
   worker at start and again whenever the `monitors` key changes. It is never stored.

Matching to Sash's head is by the connector name alone: `card1-HDMI-A-1` ends in
`HDMI-A-1`, which is the output's name in sash-wm, in `monitors` and in
`monitor.<connector>.*`.

### NVIDIA specifics

- The six "NVIDIA i2c adapter N" buses belong to the GPU, not to connectors. Hence the
  EDID matching above.
- ddcutil's NVIDIA page: on some cards I2C fails with the proprietary driver;
  `options nvidia NVreg_RegistryDwords=RMUseSwI2c=0x01;RMI2cSpeed=100` (a modprobe.d
  file, then a reboot) "sometimes enables I2C communication to work" and is "not a
  universal solution". The page says nothing about the open module, which this
  machine runs. **Recommendation:** don't set it unless the first real run fails.
- ddcutil FAQ: with NVIDIA, "DDC communication failed" or "Maximum retries exceeded"
  can show; a connector's sysfs `edid` can be empty after a hotplug (seen with
  550.54.14). An empty sysfs EDID means no match, so software fallback.
- The `I2C_M_DMA_SAFE` and `I2C_RDWR` issue above is the reason for plain read/write.
- NVIDIA MST hubs may expose no I2C bus at all for the monitors behind them (ddcutil
  FAQ).

## 2. Which process does it

**Not sash-wm. Confirmed.**

- Every transaction blocks for 40–50 ms by design. A stuck or NVIDIA-retrying bus can
  block in the kernel for much longer.
- sash-wm's main loop paces frames at up to 240 Hz, so a 4 ms budget. A thread inside
  sash-wm would avoid the stall, but it would add device access and trust to the one
  process that must never misbehave, for no gain.
- Monitor brightness is device state that the monitor keeps itself (like the volume
  PipeWire keeps), not a Sash setting. sash-wm doesn't need to own it.
- The one part that does belong in sash-wm is the gamma fallback (B3), because sash-wm
  holds DRM master and already sets the ramp.

**The shell, on its own threads**, not on the existing "sash-system" thread: that
thread also does volume, and a 1 s DDC deadline must never delay a volume key. There is
one worker per DDC bus ("sash-ddc", at most 8). Each holds the open fd, a latest-value
slot and a reply channel to calloop, as the system thread does today. A worker starts
when its connector is found and ends when the connector goes.

**Settings goes through the shell, never to i2c itself.** Two processes on one bus
corrupt each other's replies (flock helps against ddcutil, but one owner is simpler),
and only one process then needs the device. The route, recommended, follows the
`notifications.dnd` precedent:

- Settings sets `monitor.<connector>.brightness` through `sash_settings_v1`.
- sash-wm checks the value and relays it to every bound client, the shell included.
  For DDC and backlight displays it never stores it.
- The shell writes the value to the monitor. It also sets the key itself with the
  value read back, so Settings, quick settings and the indicator agree.

The alternative is a D-Bus interface on the shell. It adds a new bus API that any
session process could call, for nothing the relay doesn't already give. The relay also
lets sash-wm use the same key for the gamma fallback (B3).

### Permissions

| Option | What it grants | Notes |
| --- | --- | --- |
| a. Group `i2c` (`GROUP="i2c", MODE="0660"` on every i2c-dev node, as i2c-tools' 60-i2c-tools.rules does), user added to the group | **every** i2c bus to every process of the user, always (also while another user's session is active, and over ssh) | Here that includes the PIIX4 SMBus with the DDR5 SPD hubs (`spd5118` at 13-0051 and 13-0053). Writing an SPD EEPROM can make a memory module unbootable. Needs a group change and a re-login. ddcutil's file mentions it as more robust after resume |
| b. `uaccess` on every i2c-dev node | every bus, to the **active** seat session only (logind ACLs, removed on VT switch) | still includes the SMBus |
| **c. `uaccess` only on buses whose parent is a display controller** (`ATTRS{class}=="0x03*"`) | the GPU's DDC buses (EDID EEPROM, DDC/CI, HDCP), to the active seat session only | **Recommended.** The first rule of ddcutil's `60-ddcutil-i2c.rules`. Excludes the SMBus here (class 0x0c05). No group, no re-login |
| d. An out-of-tree `ddcci` kernel driver (ddcci-driver-linux, GPL-2.0, DKMS) | backlight devices; logind's `SetBrightness` then works with no rule | Out-of-tree on a 7.3 CachyOS kernel (breaks on kernel updates), probes every bus at load (slow-boot reports), and on NVIDIA can't name the connector either. Not recommended. Sash still works with it (EBUSY above, then the logind path) |
| e. A root helper or polkit action | a narrow API | A new privileged program for a small gain; logind's `TakeDevice` doesn't hand out i2c nodes. Not proposed |

**What option c still allows.** Any process of the logged-in user (Flatpak apps only
with `--device=all`) can talk to any device on the GPU's display buses:

- **EDID EEPROM (0x50):** most monitors write-protect it, but some cheap panels and
  KVMs don't. A write there can corrupt the EDID. The monitor then shows wrong modes
  or none until the EDID is reflashed. (Reports of i2c probing tools corrupting
  EEPROMs are why i2c-tools warns on writes.)
- **DDC/CI (0x37):** every VCP code, including factory and manufacturer codes
  (0xE0–0xFF). On some models these reach service menus, input switching, power-off,
  or firmware-update paths.
- **HDCP (0x3A on HDMI):** a writer can disturb the link (a black screen until the
  next modeset), not damage it.

This is the same trust that every desktop using ddcutil gives (KDE's PowerDevil links
libddcutil; GNOME extensions call ddcutil). Sash itself writes only Set VCP 0x10 and
reads EDID and VCP 0x10. It never writes to 0x50 or 0x3A, and no other VCP code.

### The owner's one-time setup (recommended option c)

```
# /etc/modules-load.d/sash-i2c-dev.conf
i2c-dev
```

```
# /etc/udev/rules.d/60-sash-ddc.rules
# The logged-in seat user may use the i2c buses of display controllers (DDC/CI and
# EDID), nothing else: the SMBus (memory SPD, sensors) stays root's.
SUBSYSTEM=="i2c-dev", KERNEL=="i2c-[0-9]*", ATTRS{class}=="0x03*", TAG+="uaccess"
```

Then, once:

```
sudo modprobe i2c-dev
sudo udevadm control --reload
sudo udevadm trigger --subsystem-match=i2c-dev --action=add
```

A reboot does the same. The number 60 puts the rule before systemd's
`73-seat-late.rules`, which turns the `uaccess` tag into ACLs.

To check: `ls /dev/i2c-*` should show 0–12 (the SMBus nodes 13–15 too, but root-only),
and `getfacl /dev/i2c-0` should show `user:user:rw-`.

Only if DDC/CI then fails on the NVIDIA card, try:

```
# /etc/modprobe.d/nvidia-i2c.conf
options nvidia NVreg_RegistryDwords=RMUseSwI2c=0x01;RMI2cSpeed=100
```

Reboot after adding it. Check with `grep RegistryDwords /proc/driver/nvidia/params`.
It is undocumented by NVIDIA, so remove it if it changes nothing.

When packaging resumes, the .deb would ship the two files under
`/usr/lib/modules-load.d/` and `/usr/lib/udev/rules.d/`.

## 3. Software dimming fallback (gamma ramp)

For a display whose DDC/CI doesn't answer, sash-wm can scale the CRTC ramp it already
sets for night light (`night_light::ramp`, `apply_gamma` per head).

- **Combining with night light:** each channel's entry = i/(size−1) × 65535 ×
  warmth factor[c] × dim. One ramp, one `set_gamma`. It is set only between flips, as
  now, and it costs nothing per frame and draws no frame. Night light stays global and
  the dim factor is per head. The `Gamma` state gains the per-head dim, and the
  `applied` and `refused` checks compare (warmth, dim).
- **Mapping (PROPOSAL):** the ramp scales encoded (gamma-2.2) values, so a factor k
  gives about k^2.2 of the luminance. For the slider's percent p to mean roughly p% of
  the light, as a backlight change would: k = (p/100)^(1/2.2). The lowest is the bar's
  5% (about 26% encoded), which is about 5% of the light; whites around 15 nits on a
  300-nit panel are still readable.
- **What it looks like, honestly:** it is not a backlight change.
  - Whites and colours get darker; black stays at the panel's black level, because the
    backlight still shines. Contrast drops by the same factor, so at 30% dark greys
    blend into black on an IPS or VA panel.
  - No power saved and no glow or bleed reduced.
  - Fewer output codes, so smooth gradients can band at low settings: an 8-bit link at
    30% uses about 150 of 256 levels. The LUT is often 1024 entries, and dithering
    depends on the driver.
- **What it doesn't touch:** screenshots and screen sharing (the ramp is after
  composition, which is right), and the cursor plane (the ramp is CRTC-wide, so the
  cursor dims too, which is also right). On VT switch and exit sash-wm already restores
  daylight, and that restores full brightness too.
- **Nested:** there is no CRTC, so no dimming. The bar stays unavailable, as night
  light does today.
- **Settings keys (closed list, owner decision):**
  - `monitor.<connector>.brightness` (5..100 in steps of 5), under "monitors". sash-wm
    relays it and never stores it for DDC or backlight displays. For a gamma display
    it is the dim value.
  - Whether the dim value is **kept per connector in the state file** (like `.scale`;
    it survives a login) or **session-only** (back to 100% at login; no new saved
    setting).
  - Recommendation: kept, because a dimmed monitor coming back at full brightness at
    every login is the annoyance this exists to fix.
  - `monitor.<connector>.brightness_via` (sent only: `ddc`, `backlight`, `software`,
    `none`), set by the shell for DDC and backlight displays and by sash-wm for the
    rest, so the UI can say what the slider does.
- Hardware and software are never combined on one display (no "extra dim" below the
  monitor's own minimum). That would be a later question.

## 4. UI

Existing values (docs/design.md): the quick settings brightness bar is "the same bar
with the sun glyph 20" as volume (34 high, radius 13, fill 8%, accent fill to the
level). It moves in 5% steps and never goes below 5%. The keys move 5%. The volume and
brightness indicator is 377 × 55 and shows the sun.

- **Quick settings (PROPOSAL):**
  - The bar acts on **the display of the dock it opened from**. Each display has a
    dock, and the panel opens on that display: the "the dock's monitor" rule M1.8b
    uses for the Layout switch.
  - When more than one display can be dimmed, a 34 × 34 radius 13 arrow button
    (chevron 15) stands beside the bar, exactly like volume's output button. It opens
    one row per other display: its number and size note ("Display 2, 27 inch", never
    the EDID name) over its own bar, at most six rows, then scrolling. With one display
    there is no arrow and the layout is unchanged.
  - While the display doesn't answer yet, the bar shows the last value at 50% opacity
    (the existing unavailable style) until the read completes.
- **Settings > Displays (PROPOSAL):**
  - A "Brightness" row for the shown display, after Orientation: a slider 233 wide
    (like Warmth) in 5% steps, with the percentage as the row's detail.
  - The line under the title says what it does:
    - "Changes the display's own brightness" (DDC/CI or backlight);
    - "Dims the picture; the display's own brightness is not changed" (software);
    - "This display does not accept brightness changes" (none, nested).
  - No new values beyond those already in the design.
- **Brightness keys:** sash-wm already has `XF86MonBrightnessUp/Down` rows (5%). For
  several displays: **all displays**, each moved 5% and clamped on its own, so their
  difference is kept (KDE 6.2 does this), and the indicator shows the active monitor's
  value. The other choice is the active monitor only. Owner decision.
- **Rate limit:** each worker has a latest-value slot.
  - A drag replaces the slot. When the worker is free it takes the newest value, sends
    Set VCP, and waits the spec's 50 ms. So at most one write is in flight per monitor,
    and values the monitor had no time for are skipped, never queued.
  - Many monitors save every change to their own NVRAM. KDE's PowerDevil (6.1) applies
    a new value only after a half-second pause "to reduce the risk of shortened monitor
    lifespans", and stopped animating brightness.
  - PROPOSAL: during a drag, at most one write every 250 ms per monitor (4 a second;
    the bar itself follows the pointer at once). The value at release, a key press or
    a click is written as soon as the bus is free. With 5% steps a full drag is at most
    19 values and usually 4–8 writes. KDE's half-second rule is the more cautious
    alternative.
- **Reading the value:** monitors have no change notification that works widely. MCCS
  has VCP 0x02 "new control value" and 0x52 "active control", but support is poor.
  So the shell reads VCP 0x10 at these times, and never polls while nothing is shown:
  - at start and after a hotplug (on the worker);
  - when quick settings opens;
  - when Settings shows Displays (one Get per display, about 50–100 ms each).
  A change made with the monitor's own buttons therefore shows the next time a panel
  opens.
- The display's number and size come from sash-wm's existing keys. The EDID model name
  is never shown, logged or recorded.

## 5. Risks and limits

- **Monitors that lie or are slow:**
  - max ≠ 100 (scaled);
  - max 0 or rc 0x01 (none);
  - null messages (retried);
  - sets accepted but applied only later, or ignored while the monitor's own menu is
    open;
  - replies with bad checksums (dropped);
  - monitors that need longer than 40 ms. A per-monitor adaptive wait, as ddcutil has,
    is a later option. The constants are 40 and 50 ms.
  - After 3 failed transactions in a row the display falls back to software dimming
    for the session, or until the next hotplug or panel open. A late answer never jams
    the UI, because every reply comes back through the channel.
- **DDC/CI turned off in the monitor's menu:** NAK at 0x37 while EDID at 0x50 still
  reads. ddcutil's FAQ lists this as the first thing to check. Settings' line says
  "This display does not accept brightness changes. DDC/CI may be off in its menu."
- **Standby and screen off:** many monitors ignore DDC while asleep. The shell writes
  nothing while `power.screen_off` has the display dark, and reads again when it wakes.
- **KVM switches and docks:**
  - KVMs often emulate EDID and drop DDC/CI. The EDID then matches, but 0x37 NAKs or
    times out, so the display falls back.
  - USB-C docks and hubs with MST behave as below.
  - A KVM switched to another computer makes writes fail. That is the 3-failure rule
    again, until hotplug.
- **DisplayPort MST:**
  - The kernel gives MST ports AUX i2c adapters; writes work since 5.11.
  - The same monitor can appear on two buses, one a non-answering "phantom".
  - NVIDIA MST may give no bus at all.
  - Matching by EDID handles the duplicate, because only one bus answers 0x37.
  - Daisy chains of identical monitors with identical EDIDs fall back to software
    (§1, step 4).
- **Several monitors:**
  - One worker per bus, so a slow monitor never delays another.
  - Two connectors sharing one bus can't happen.
  - Identical EDIDs on NVIDIA mean software dimming for both.
  - A laptop panel joins the same per-connector model: `eDP-1` maps to the
    logind/backlight path that exists today.
- **Other programs:** ddcutil, KDE's or GNOME's tools, or the `ddcci` kernel driver on
  the same bus. Sash shares ddcutil's flock and leaves the bus alone on EBUSY.
- **Permissions after resume:** `uaccess` ACLs can be briefly missing. The worker
  reopens once on EACCES.
- **Trust:** see §2. Any user process can also do what Sash does.
- **Testing without hardware:**
  - The i2c layer sits behind a trait, `trait DdcBus { fn write(&mut self, addr: u16,
    bytes: &[u8]) -> io::Result<()>; fn read(&mut self, addr: u16, buf: &mut [u8]) ->
    io::Result<usize>; }`, so the real `/dev/i2c-N` code is a thin file of about 50
    lines.
  - A stand-in monitor implements the device side: the EDID EEPROM, the DDC/CI state
    machine with checksums, max, current, and modes for null replies, bad checksums,
    NAK (DDC off), slow replies, lying max and ignored sets. It runs with a fake clock,
    so the timing and rate-limit tests take no wall time.
  - Discovery is tested on fixture trees standing in for `/sys/class/drm` and
    `/sys/bus/i2c/devices` (an NVIDIA layout like this machine's, an AMD layout with
    `ddc` links, MST duplicates, identical EDIDs), as brightness.rs already does with
    fixture roots.
  - A pty or socket can't take `I2C_SLAVE` (ENOTTY), and `i2c-stub` needs root, so
    the real ioctl file is verified only by the owner's first run on hardware.
  - The gamma side is pure (`ramp` with a dim factor) and testable like night light's
    tests today.

## 6. Step plan

| Step | Contents | Tests | Owner decision first |
| --- | --- | --- | --- |
| **B1** plumbing | sash-shell: discovery (sysfs, `ddc` links, EDID matching), the `DdcBus` trait and the `/dev/i2c-N` file (nix `ioctl` and `fs` features), the DDC/CI codec, per-bus workers with the latest-value slot, flock, retries and deadline. The keys `monitor.<connector>.brightness` (relayed by sash-wm, not stored) and `.brightness_via`. The laptop path moved onto the same per-connector model | codec (checksums, null message, bad replies), the stand-in monitor in every mode, rate limit with a fake clock, discovery fixtures, the relay in sash-wm's harness, a check that sash-wm never opens `/dev/i2c` | the udev rule (option c) or another option; the two keys on the closed list; the relay versus a D-Bus API |
| **B2** UI | quick settings: the bar on the dock's display and the arrow with the other displays; Settings > Displays: the Brightness row and its line; keys over several displays; the indicator showing the active display; reading on open | goldens at scales 1, 1.5 and 2, dark and light; accessible names; keyboard; small-size goldens (Settings) | design values (PROPOSAL above); keys on all displays or the active one |
| **B3** gamma fallback | sash-wm: the per-head dim factor in the ramp with night light; `brightness_via=software`; kept per connector, or session-only | ramp tests (bounded, rising, warmth × dim), DRM apply and refuse paths, restore on pause and exit | whether to build it at all; the mapping and its floor; kept or session-only |

The first run on the owner's monitor (B1) is the owner's: after the one-time setup,
Sash logs (without the model name) which bus matched `HDMI-A-1` and whether Get VCP
0x10 answered.

## Sources

- VESA, *Display Data Channel Command Interface (DDC/CI) Standard*, v1.1, 2004; VESA,
  *Monitor Control Command Set (MCCS)*, v2.2a and v3.0 (members only; the structures
  above as quoted by ddcutil and ddcci-driver-linux).
- Linux kernel, "Implementing I2C device drivers in userspace",
  https://docs.kernel.org/i2c/dev-interface.html
- ddcutil: "Special Nvidia Driver Settings", https://www.ddcutil.com/nvidia/; "I2C
  Permissions", https://www.ddcutil.com/i2c_permissions/; FAQ,
  https://www.ddcutil.com/faq/; the rule file
  https://github.com/rockowitz/ddcutil/blob/master/data/usr/lib/udev/rules.d/60-ddcutil-i2c.rules;
  issue on `I2C_RDWR` and NVIDIA, https://github.com/rockowitz/ddcutil/issues/282
- KDE: "PowerDevil in Plasma 6.0 and beyond" (libddcutil handles held only briefly so
  other DDC tools work; hotplug from 6.1; new values applied after a half-second delay
  to spare monitors; `POWERDEVIL_NO_DDCUTIL=1`),
  https://blogs.kde.org/2024/04/23/powerdevil-in-plasma-6.0-and-beyond/; "Brightness
  controls for all your displays" (Plasma 6.2: per display, keys keep differences,
  KWin software brightness for displays without hardware control),
  https://blogs.kde.org/2024/09/04/brightness-controls-for-all-your-displays/; bug
  reports of DDC writes failing and PowerDevil giving up (e.g.
  https://bugs.kde.org/show_bug.cgi?id=512820,
  https://bugs.kde.org/show_bug.cgi?id=482713)
- GNOME: "This Week in GNOME #211" (GNOME 49: brightness in quick settings works with
  HDR and multiple monitors), https://thisweek.gnome.org/posts/2025/08/twig-211/;
  https://release.gnome.org/49/; long-standing DDC/CI requests
  https://gitlab.gnome.org/GNOME/gnome-settings-daemon/issues/22,
  https://gitlab.gnome.org/GNOME/gnome-control-center/-/issues/1574. Whether GNOME
  drives DDC/CI natively was not confirmed from these sources; the common route is an
  extension calling ddcutil (e.g. "Adjust Display Brightness 2").
- ddcci-driver-linux (out-of-tree DDC/CI backlight driver),
  https://gitlab.com/ddcci-driver-linux/ddcci-driver-linux
