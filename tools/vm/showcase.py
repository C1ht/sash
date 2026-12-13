# SPDX-License-Identifier: Apache-2.0
#
# Screenshots of Sash for the README, from the test VM's own display (QEMU screendump;
# never the host's screen). The release sash-wm on DRM with the release sash-shell and
# sash-settings, as in desktop.py; made-up content only (notifications from "Alex
# Doe"; terminals in the throwaway guest). Every picture is looked at before it is
# kept (docs/screenshots/).
#   readme-tiled.png      three foot windows tiled, the dock
#   readme-launcher.png   the launcher over them
#   readme-quick.png      quick settings
#   readme-calendar.png   the calendar with two notifications
#   readme-settings.png   Settings
#   readme-light.png      the light theme
#
# Usage: python3 -I tools/vm/showcase.py [OUTDIR]   (default ~/.cache/sash/vm/showcase)

import os
import re
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import vm as vmlib  # noqa: E402
from vm import VM  # noqa: E402

WORKDIR = os.path.join(vmlib.CACHE, "guest")
OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.join(vmlib.CACHE, "showcase")
RELEASE = "/mnt/sash/sash-wm-release"
STATE = "/home/sash/.local/state/sash"
os.makedirs(OUT, exist_ok=True)


def sh(vm, command, timeout=120):
    return vm.run(command, timeout=timeout)[0]


def shot(vm, name):
    vm.screendump(os.path.join(OUT, f"{name}.png"))
    print("wrote", name, flush=True)


def dock_span(vm, w, h):
    """The dock's left and right edges on its middle row (it differs from the
    wallpaper there), from a PPM screendump."""
    ppm = os.path.join(OUT, "probe.ppm")
    vm.screendump(ppm, fmt="ppm")
    with open(ppm, "rb") as f:
        data = f.read()
    os.remove(ppm)
    pixels = data.split(maxsplit=4)[4]
    y = h - 13 - 97 // 2
    row = pixels[y * w * 3:(y + 1) * w * 3]
    px = lambda x: row[x * 3:x * 3 + 3]
    back = px(2)
    differs = [x for x in range(w) if sum(abs(a - b) for a, b in zip(px(x), back)) > 24]
    return (differs[0], differs[-1]) if differs else None


def click(vm, x, y, w, h):
    vm.pointer_abs(x, y, w, h)
    time.sleep(0.3)
    vm.button("left", True)
    time.sleep(0.05)
    vm.button("left", False)


def launch(vm, text):
    vm.keys("meta_l", "spc")
    time.sleep(1.2)
    vm.type_text(text)
    time.sleep(0.4)
    vm.keys("ret")
    time.sleep(2.5)


vm = VM(WORKDIR, vmlib.image_path(), os.path.join(vmlib.CACHE, "sash.iso"))
vm.start()
try:
    vm.login()
    sh(vm, "dmesg -n 1; mkdir -p /mnt/sash; mountpoint -q /mnt/sash || mount -o ro /dev/sr0 /mnt/sash")
    sh(vm, "install -o root -g root -m 0755 /mnt/sash/sash-shell /mnt/sash/sash-settings /usr/bin/")
    sh(vm, f"rm -rf {STATE}")
    sh(vm, "DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends "
           "dbus-user-session libnotify-bin >/dev/null 2>&1; true", timeout=900)
    sh(vm, "systemctl stop sash-session 2>/dev/null; chvt 1; sleep 1")
    sh(vm, f"/mnt/sash/start-session.sh {RELEASE}; sleep 5")
    mode = sh(vm, "sed 's/\\x1b\\[[0-9;]*m//g' /tmp/sash.log | grep -o 'mode=\"[0-9x@.]*\"' | tail -1")
    W, H = map(int, re.search(r"(\d+)x(\d+)@", mode).groups())
    print(f"output {W}x{H}", flush=True)

    # Three terminals from the launcher: they tile (BSP) at the pointer.
    vm.pointer_abs(W // 2, H // 2, W, H)
    # Plain commands (type_text knows letters, digits, space, - . /).
    for command in ("uname -sr", "ls /usr/share/icons", "df -h"):
        launch(vm, "foot")
        vm.type_text(command)
        vm.keys("ret")
        time.sleep(0.6)
        vm.pointer_abs(W * 3 // 4, H // 3, W, H)
    time.sleep(1)
    vm.pointer_abs(W - 40, 40, W, H)
    time.sleep(0.6)
    shot(vm, "readme-tiled")

    vm.keys("meta_l", "spc")
    time.sleep(1.5)
    shot(vm, "readme-launcher")
    vm.keys("esc")
    time.sleep(1)

    span = dock_span(vm, W, H)
    print("dock", span, flush=True)
    y = H - 13 - 97 // 2
    clock = span[1] - 21 - 36
    volume = clock - 36 - 25 - 10
    click(vm, volume, y, W, H)
    time.sleep(1.5)
    vm.pointer_abs(W - 40, 40, W, H)
    time.sleep(0.5)
    shot(vm, "readme-quick")
    vm.keys("esc")
    time.sleep(1)

    bus = "DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/$(id -u sash)/bus"
    sh(vm, f"runuser -u sash -- env {bus} notify-send -a Mail 'Alex Doe' 'Lunch at noon?'")
    sh(vm, f"runuser -u sash -- env {bus} notify-send -a Builds 'Build finished' 'All 758 tests passed.'")
    time.sleep(1)
    click(vm, clock, y, W, H)
    time.sleep(1.5)
    vm.pointer_abs(W - 40, H // 2, W, H)
    time.sleep(0.5)
    shot(vm, "readme-calendar")
    vm.keys("esc")
    time.sleep(1)

    launch(vm, "settings")
    time.sleep(1.5)
    shot(vm, "readme-settings")
    # Tab to the search, the pages, the theme cards (Light first), Enter.
    for key in ("tab", "tab", "tab"):
        vm.keys(key)
        time.sleep(0.2)
    vm.keys("ret")
    time.sleep(1.5)
    shot(vm, "readme-light")

    sh(vm, "systemctl stop sash-session; chvt 1")
    sh(vm, f"rm -rf {STATE}; rm -f /usr/bin/sash-shell /usr/bin/sash-settings")
finally:
    vm.stop()
