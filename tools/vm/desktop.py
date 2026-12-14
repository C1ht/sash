# SPDX-License-Identifier: Apache-2.0
#
# The usable desktop in the test VM (docs/plan.md, "Usable desktop", D10): the release
# sash-wm on DRM with the release sash-shell and sash-settings installed root-owned in
# the guest's /usr/bin (where sash-wm's fixed program list looks; the guest is a
# throwaway VM). Checks, with screenshots of the guest's own display (QEMU screendump,
# looked at before keeping):
#   1. the shell starts: the wallpaper and the dock (screenshot);
#   2. Super+Space opens the launcher (screenshot); typing "foot" and Enter starts foot
#      from its desktop entry with an activation token;
#   3. Settings, an app in the launcher (search "Settings", Enter), starts with the
#      settings role; the keyboard chooses the Light theme card; sash-wm keeps it in
#      its state file (mode 0600);
#   4. after a restart of the session the setting is still there (the dock is light);
#   5. notifications (B4a): the shell holds org.freedesktop.Notifications on the
#      session's own bus in the guest; notify-send (made-up text) shows a banner
#      (screenshot);
#   6. the tray (T1): a made-up item (tray-item.py, Gio) registers with the shell's
#      watcher by its bus name and shows in the capsule (its magenta square found in
#      the screendump); a click gives it an activation token, then Activate; an
#      AppIndicator (libayatana-appindicator) registers by object path; a left click
#      on it opens its menu (it has no Activate), Tab and Enter choose its entry
#      (screenshots).
# Nothing runs on the host's display.
#
# Usage: python3 -I tools/vm/desktop.py [OUTDIR]   (default ~/.cache/sash/vm/desktop)

import os
import re
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import vm as vmlib  # noqa: E402
from vm import VM  # noqa: E402

WORKDIR = os.path.join(vmlib.CACHE, "guest")
IMAGE = vmlib.image_path()
ISO = os.path.join(vmlib.CACHE, "sash.iso")
OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.join(vmlib.CACHE, "desktop")
if not os.path.exists(os.path.join(WORKDIR, "ready")):
    sys.exit("the guest is not set up; run tools/vm/prepare.py first")
os.makedirs(OUT, exist_ok=True)
RELEASE = "/mnt/sash/sash-wm-release"
STATE = "/home/sash/.local/state/sash"
results = []


def check(name, ok, detail=""):
    results.append((name, ok))
    print(f"{'PASS' if ok else 'FAIL'}  {name}  {detail}", flush=True)


def sh(vm, command, timeout=120):
    return vm.run(command, timeout=timeout)[0]


def shot(vm, name):
    path = os.path.join(OUT, f"{name}.png")
    vm.screendump(path)
    return path


def log(vm, pattern):
    return sh(vm, f"sed 's/\\x1b\\[[0-9;]*m//g' /tmp/sash.log | grep -cE '{pattern}' || true").strip()


def magenta(path):
    """The centre of the pure magenta pixels in a PPM screendump, or None."""
    with open(path, "rb") as f:
        data = f.read()
    parts = data.split(maxsplit=4)
    w, h = int(parts[1]), int(parts[2])
    pixels = parts[4] if parts[3] == b"255" else b""
    xs, ys = [], []
    for y in range(h):
        row = pixels[y * w * 3:(y + 1) * w * 3]
        start = 0
        while True:
            i = row.find(b"\xff\x00\xff", start)
            if i < 0:
                break
            if i % 3 == 0:
                xs.append(i // 3)
                ys.append(y)
            start = i + 1
    if len(xs) < 100:
        return None
    return (sum(xs) // len(xs), sum(ys) // len(ys), len(xs))


def start(vm):
    sh(vm, "systemctl stop sash-session 2>/dev/null; chvt 1; sleep 1")
    sh(vm, f"/mnt/sash/start-session.sh {RELEASE}; sleep 4")


vm = VM(WORKDIR, IMAGE, ISO)
vm.start()
try:
    vm.login()
    sh(vm, "dmesg -n 1")
    sh(vm, "mkdir -p /mnt/sash; mountpoint -q /mnt/sash || mount -o ro /dev/sr0 /mnt/sash")
    sh(vm, "install -o root -g root -m 0755 /mnt/sash/sash-shell /mnt/sash/sash-settings "
           "/mnt/sash/sash-files /mnt/sash/sash-software /usr/bin/")
    sh(vm, f"rm -rf {STATE}")
    # The session bus and notify-send (owner, after B4a; apt in the guest, as for
    # the cursor theme; a guest set up before then lacks them). Before the session
    # starts, so its user manager has the bus.
    sh(vm, "DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends "
           "dbus-user-session libnotify-bin python3-gi gir1.2-ayatanaappindicator3-0.1 "
           ">/dev/null 2>&1; true", timeout=900)
    mode = sh(vm, "stat -c '%U %a' /usr/bin/sash-shell /usr/bin/sash-settings "
                  "/usr/bin/sash-files /usr/bin/sash-software").split()
    print("installed:", mode)
    # Files reads the shared MIME database (globs2) for types and icons.
    print("mime database:", sh(vm, "test -f /usr/share/mime/globs2 && echo present || echo missing"))

    # 1. The shell: started by sash-wm with the shell role; wallpaper and dock.
    start(vm)
    mode_line = sh(vm, "sed 's/\\x1b\\[[0-9;]*m//g' /tmp/sash.log | grep -o 'mode=\"[0-9x@.]*\"' | tail -1")
    found = re.search(r"(\d+)x(\d+)@", mode_line)
    if not found:
        print(sh(vm, "systemctl status sash-session --no-pager | tail -5; head -c 2000 /tmp/sash.log"))
        raise RuntimeError("sash-wm did not start")
    W, H = int(found.group(1)), int(found.group(2))
    print(f"output {W}x{H}")
    started = log(vm, "started a privileged client.*Shell")
    check("sash-wm starts sash-shell from /usr/bin with the shell role", started == "1",
          f"log lines: {started}")
    time.sleep(2)
    shot(vm, "01-wallpaper-and-dock")
    exited = log(vm, "sash-shell exited")
    check("the shell keeps running (no restart)", exited == "0", f"restarts: {exited}")

    # 2. The launcher: Super+Space, search, Enter starts foot.
    vm.keys("meta_l", "spc")
    time.sleep(1.5)
    shot(vm, "02-launcher")
    vm.type_text("foot")
    time.sleep(0.5)
    shot(vm, "03-launcher-search")
    vm.keys("ret")
    time.sleep(3)
    foot = sh(vm, "pgrep -u sash -x foot | wc -l").strip()
    check("the launcher starts foot from its desktop entry (Super+Space, typing, Enter)",
          foot != "0", f"foot processes: {foot}")
    tokens = log(vm, "activation token issued.*Shell")
    check("the launch carried a shell activation token", tokens != "0", f"log lines: {tokens}")
    shot(vm, "04-foot-launched")

    # 3. Settings from the launcher: it is an app there; search and Enter.
    vm.keys("meta_l", "spc")
    time.sleep(1.5)
    vm.type_text("settings")
    time.sleep(0.5)
    vm.keys("ret")
    time.sleep(3)
    settings = log(vm, "started a privileged client.*Settings")
    check("Settings, started from the launcher, has the settings role",
          settings == "1", f"log lines: {settings}")
    shot(vm, "05-settings")
    unfocused = log(vm, "mapped unfocused")
    print("windows mapped unfocused (typing guard):", unfocused, flush=True)
    print(sh(vm, "sed 's/\\x1b\\[[0-9;]*m//g' /tmp/sash.log | "
                 "grep -E 'mapped unfocused|activation|privileged client' | tail -12"), flush=True)
    # The keyboard: Tab to the search, Tab to the pages, Tab to the theme cards (on
    # Light, the first), Enter (sash-settings' test three_tabs_reach_the_light_card).
    for key in ("tab", "tab", "tab"):
        vm.keys(key)
        time.sleep(0.2)
    vm.keys("ret")
    time.sleep(1.5)
    shot(vm, "06-light")
    kept = sh(vm, f"cat {STATE}/settings 2>/dev/null; stat -c '%a' {STATE}/settings 2>/dev/null")
    check("Settings changes the appearance; sash-wm keeps it in its state file (0600)",
          "appearance=light" in kept and kept.strip().endswith("600"), kept.replace("\n", " ")[-80:])

    # 4. A restart of the session: the setting holds.
    start(vm)
    time.sleep(2)
    shot(vm, "07-after-restart")
    applied = log(vm, "started a privileged client.*Shell")
    still = sh(vm, f"grep -c appearance=light {STATE}/settings").strip()
    check("after a restart the shell starts again and the setting is still kept",
          applied == "1" and still == "1", f"shell starts: {applied}, kept: {still}")
    # 5. Notifications: the shell serves the session's bus; notify-send shows a banner.
    bus = "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u sash)/bus"
    owner = sh(vm, f"runuser -u sash -- env {bus} busctl --user call "
                   "org.freedesktop.Notifications /org/freedesktop/Notifications "
                   "org.freedesktop.Notifications GetServerInformation 2>&1")
    check("the shell holds org.freedesktop.Notifications on the session bus",
          '"Sash" "Sash"' in owner, owner.strip()[-80:])
    sh(vm, f"runuser -u sash -- env {bus} notify-send -a Mail 'Alex Doe' 'Lunch at noon?' 2>&1")
    time.sleep(1.5)
    banners = log(vm, "layer surface mapped.*namespace=notification")
    check("notify-send shows a banner (a notification layer surface maps)",
          banners != "0", f"log lines: {banners}")
    shot(vm, "08-notification")

    # 6. The tray: a made-up item registers by its bus name and shows; a click gives
    # it a token, then Activate; an AppIndicator registers by object path.
    uid = sh(vm, "id -u sash").strip()
    sh(vm, "rm -f /tmp/tray-calls /tmp/tray-raw.pid /tmp/tray-ayatana.pid; "
           "touch /tmp/tray-calls; chmod 666 /tmp/tray-calls")
    # In a subshell: sh() appends "; echo ..." to the command.
    sh(vm, f"(runuser -u sash -- env {bus} nohup python3 /mnt/sash/tray-item.py raw "
           "/tmp/tray-raw.pid /tmp/tray-calls >/dev/null 2>&1 &)")
    time.sleep(3)
    listed = sh(vm, f"runuser -u sash -- env {bus} busctl --user get-property "
                    "org.kde.StatusNotifierWatcher /StatusNotifierWatcher "
                    "org.kde.StatusNotifierWatcher RegisteredStatusNotifierItems 2>&1")
    check("a tray item registers with the shell's watcher (by its bus name)",
          "/StatusNotifierItem" in listed, listed.strip()[-80:])
    ppm = os.path.join(OUT, "tray.ppm")
    vm.screendump(ppm, fmt="ppm")
    found = magenta(ppm)
    os.remove(ppm)
    check("its icon shows in the dock's capsule", found is not None and found[1] > H - 110,
          f"magenta at {found}")
    if found:
        vm.pointer_abs(found[0], found[1], W, H)
        time.sleep(0.3)
        vm.button("left", True)
        time.sleep(0.05)
        vm.button("left", False)
        time.sleep(2)
    calls = sh(vm, "cat /tmp/tray-calls").split("\n")
    calls = [c.strip() for c in calls if c.strip()]
    tokened = (len(calls) >= 3 and calls[-2].startswith("token ")
               and calls[-2] != "token 0" and calls[-1] == "activate")
    check("a click gives the item an activation token, then Activate", tokened,
          " | ".join(calls[-3:]))
    wayland = sh(vm, f"ls /run/user/{uid}/ | grep -m1 '^wayland-[0-9]*$'").strip()
    sh(vm, f"(runuser -u sash -- env {bus} XDG_RUNTIME_DIR=/run/user/{uid} "
           f"WAYLAND_DISPLAY={wayland} GDK_BACKEND=wayland nohup python3 "
           "/mnt/sash/tray-item.py ayatana /tmp/tray-ayatana.pid /tmp/tray-calls "
           ">/dev/null 2>&1 &)")
    time.sleep(4)
    listed = sh(vm, f"runuser -u sash -- env {bus} busctl --user get-property "
                    "org.kde.StatusNotifierWatcher /StatusNotifierWatcher "
                    "org.kde.StatusNotifierWatcher RegisteredStatusNotifierItems 2>&1")
    check("an AppIndicator (libayatana) registers by object path",
          "/org/ayatana/NotificationItem/" in listed, listed.strip()[-120:])
    # Its icon follows the first one in the capsule (21 wide, 8 apart; found again:
    # the dock grew). It has no Activate: a left click opens its menu; Tab reaches the
    # entry, Enter chooses it.
    vm.screendump(ppm, fmt="ppm")
    found = magenta(ppm)
    os.remove(ppm)
    if found:
        vm.pointer_abs(found[0] + 29, found[1], W, H)
        time.sleep(0.3)
        vm.button("left", True)
        time.sleep(0.05)
        vm.button("left", False)
        time.sleep(2)
        shot(vm, "10-tray-menu")
        vm.keys("tab")
        time.sleep(0.3)
        vm.keys("ret")
        time.sleep(2)
    calls = [c.strip() for c in sh(vm, "cat /tmp/tray-calls").split("\n") if c.strip()]
    check("an AppIndicator's menu opens on a left click and its entry is chosen",
          calls[-1:] == ["chosen"], " | ".join(calls[-3:]))
    exited = log(vm, "sash-shell exited")
    check("the shell keeps running with the tray", exited == "0", f"restarts: {exited}")
    vm.pointer_abs(W // 2, H // 3, W, H)
    time.sleep(0.5)
    shot(vm, "09-tray")
    for pidfile in ("/tmp/tray-raw.pid", "/tmp/tray-ayatana.pid"):
        sh(vm, f"test -s {pidfile} && kill $(cat {pidfile}) 2>/dev/null; true")
    sh(vm, "cp /tmp/sash.log /tmp/sash-desktop.log; systemctl stop sash-session; chvt 1")
    # Leave the guest as it was for the other scenarios: no kept settings (this run
    # chose Light) and no installed shell, Settings, Files or Software.
    sh(vm, f"rm -rf {STATE}; rm -f /usr/bin/sash-shell /usr/bin/sash-settings /usr/bin/sash-files "
           "/usr/bin/sash-software")
finally:
    vm.stop()
    print(f"\n{sum(ok for _, ok in results)} of {len(results)} checks passed")
