# SPDX-License-Identifier: Apache-2.0
#
# Screenshots of Sash for the README, from the test VM's own display (QEMU screendump;
# never the host's screen). The release sash-wm on DRM with the release sash-shell and
# sash-settings, as in desktop.py; made-up content only (notifications from "Alex
# Doe"; terminals in the throwaway guest). Every picture is looked at before it is
# kept (docs/screenshots/).
#   readme-desktop.png    the launcher over the empty desktop
#   readme-tiled.png      three foot windows tiled, the dock
#   readme-quick.png      quick settings
#   readme-calendar.png   the calendar with two notifications
#   readme-settings.png   Settings
#   readme-light.png      the light theme
# With WALLPAPER (a .jpg or .png the owner chose), it is copied to the guest's
# ~/Pictures on a second small disc and set as the wallpaper before the session
# starts (the file is only copied; sash-shell decodes it in the guest).
#
# Usage: python3 -I tools/vm/showcase.py [OUTDIR [WALLPAPER]]
#        (default OUTDIR ~/.cache/sash/vm/showcase)

import os
import re
import shutil
import subprocess
import sys
import time

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import vm as vmlib  # noqa: E402
from vm import VM  # noqa: E402

WORKDIR = os.path.join(vmlib.CACHE, "guest")
OUT = sys.argv[1] if len(sys.argv) > 1 else os.path.join(vmlib.CACHE, "showcase")
RELEASE = "/mnt/sash/sash-wm-release"
STATE = "/home/sash/.local/state/sash"
WALLPAPER = sys.argv[2] if len(sys.argv) > 2 else None
os.makedirs(OUT, exist_ok=True)
EXTRA = None
if WALLPAPER:
    ext = os.path.splitext(WALLPAPER)[1].lower()
    if ext not in (".jpg", ".jpeg", ".png"):
        sys.exit("the wallpaper must be a .jpg, .jpeg or .png")
    disc = os.path.join(OUT, "disc")
    shutil.rmtree(disc, ignore_errors=True)
    os.makedirs(disc)
    shutil.copyfile(WALLPAPER, os.path.join(disc, "wallpaper" + ext))
    EXTRA = os.path.join(OUT, "wallpaper.iso")
    subprocess.run(["xorriso", "-as", "mkisofs", "-quiet", "-R", "-J", "-o", EXTRA, disc],
                   check=True)
    shutil.rmtree(disc)


def sh(vm, command, timeout=120):
    return vm.run(command, timeout=timeout)[0]


def shot(vm, name):
    vm.screendump(os.path.join(OUT, f"{name}.png"))
    print("wrote", name, flush=True)


def dock_span(vm, w, h):
    """The dock's left and right edges on its middle row, from a PPM screendump: from
    the centre outwards while the pixels stay dark (the dark theme's dock; the
    wallpaper around it is lighter)."""
    ppm = os.path.join(OUT, "probe.ppm")
    vm.screendump(ppm, fmt="ppm")
    with open(ppm, "rb") as f:
        data = f.read()
    os.remove(ppm)
    pixels = data.split(maxsplit=4)[4]
    y = h - 13 - 97 // 2
    row = pixels[y * w * 3:(y + 1) * w * 3]
    dark = lambda x: sum(row[x * 3:x * 3 + 3]) < 240
    # The middle may be a glyph or a tile; start from the first dark pixel near it.
    centre = next((w // 2 + d for d in range(0, 200) if dark(w // 2 + d)), None)
    if centre is None:
        return None
    left, right = centre, centre
    gap = 0
    while right + 1 < w and gap < 40:
        right += 1
        gap = 0 if dark(right) else gap + 1
    right -= gap
    gap = 0
    while left > 0 and gap < 40:
        left -= 1
        gap = 0 if dark(left) else gap + 1
    left += gap
    return (left, right)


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


vm = VM(WORKDIR, vmlib.image_path(), os.path.join(vmlib.CACHE, "sash.iso"), extra_iso=EXTRA)
vm.start()
try:
    vm.login()
    sh(vm, "dmesg -n 1; mkdir -p /mnt/sash; mountpoint -q /mnt/sash || mount -o ro /dev/sr0 /mnt/sash")
    sh(vm, "install -o root -g root -m 0755 /mnt/sash/sash-shell /mnt/sash/sash-settings /usr/bin/")
    sh(vm, f"rm -rf {STATE}")
    sh(vm, "DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends "
           "dbus-user-session libnotify-bin >/dev/null 2>&1; true", timeout=900)
    if WALLPAPER:
        name = "wallpaper" + os.path.splitext(WALLPAPER)[1].lower()
        sh(vm, "mkdir -p /mnt/extra; mountpoint -q /mnt/extra || mount -o ro /dev/sr1 /mnt/extra")
        sh(vm, f"install -d -o sash -g sash /home/sash/Pictures; install -o sash -g sash -m 0644 "
               f"/mnt/extra/{name} /home/sash/Pictures/{name}; umount /mnt/extra")
        sh(vm, f"install -d -o sash -g sash -m 0700 /home/sash/.local /home/sash/.local/state {STATE}")
        sh(vm, f"echo wallpaper=/home/sash/Pictures/{name} > {STATE}/settings; "
               f"chown sash:sash {STATE}/settings; chmod 0600 {STATE}/settings")
    sh(vm, "systemctl stop sash-session 2>/dev/null; chvt 1; sleep 1")
    sh(vm, f"/mnt/sash/start-session.sh {RELEASE}; sleep 5")
    mode = sh(vm, "sed 's/\\x1b\\[[0-9;]*m//g' /tmp/sash.log | grep -o 'mode=\"[0-9x@.]*\"' | tail -1")
    W, H = map(int, re.search(r"(\d+)x(\d+)@", mode).groups())
    print(f"output {W}x{H}", flush=True)

    # The empty desktop with the launcher open: the wallpaper and the glass over it.
    vm.pointer_abs(W - 40, 40, W, H)
    time.sleep(0.6)
    vm.keys("meta_l", "spc")
    time.sleep(1.5)
    shot(vm, "readme-desktop")
    vm.keys("esc")
    time.sleep(0.6)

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

    # The rest over the bare wallpaper: close the terminals (mod+Q, focus moves on).
    for _ in range(3):
        vm.keys("meta_l", "q")
        time.sleep(0.8)
    time.sleep(0.5)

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
    # Alone on the screen it tiles over everything: float it (mod+F), then make it
    # narrower and shorter and move it to the middle, 34 px a press.
    vm.keys("meta_l", "f")
    time.sleep(0.5)
    for chord, times in ((("ctrl", "shift", "h"), 20), (("ctrl", "shift", "k"), 5),
                         (("ctrl", "l"), 10), (("ctrl", "j"), 2)):
        for _ in range(times):
            vm.keys("meta_l", *chord)
            time.sleep(0.08)
    vm.pointer_abs(W - 40, 40, W, H)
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
    sh(vm, f"rm -rf {STATE} /home/sash/Pictures/wallpaper.*; "
           "rm -f /usr/bin/sash-shell /usr/bin/sash-settings")
finally:
    vm.stop()
