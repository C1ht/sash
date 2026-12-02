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
#   3. the launcher's Settings pill starts Settings (the settings role); the keyboard
#      chooses Light; sash-wm keeps it in its state file (mode 0600);
#   4. after a restart of the session the setting is still there (the dock is light).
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


def start(vm):
    sh(vm, "systemctl stop sash-session 2>/dev/null; chvt 1; sleep 1")
    sh(vm, f"/mnt/sash/start-session.sh {RELEASE}; sleep 4")


vm = VM(WORKDIR, IMAGE, ISO)
vm.start()
try:
    vm.login()
    sh(vm, "dmesg -n 1")
    sh(vm, "mkdir -p /mnt/sash; mountpoint -q /mnt/sash || mount -o ro /dev/sr0 /mnt/sash")
    sh(vm, "install -o root -g root -m 0755 /mnt/sash/sash-shell /mnt/sash/sash-settings /usr/bin/")
    sh(vm, f"rm -rf {STATE}")
    mode = sh(vm, "stat -c '%U %a' /usr/bin/sash-shell /usr/bin/sash-settings").split()
    print("installed:", mode)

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

    # 3. Settings from the launcher's footer: the pill is the first footer button (no
    # file manager in the guest), 34 from the panel's left and bottom edges.
    vm.keys("meta_l", "spc")
    time.sleep(1.5)
    left = (W - 987) // 2
    bottom = H - 110 - 21
    x, y = left + 34 + 45, bottom - 34 - 17
    vm.pointer_abs(x, y, W, H)
    time.sleep(0.3)
    vm.button("left", True)
    vm.button("left", False)
    time.sleep(3)
    settings = log(vm, "started a privileged client.*Settings")
    check("the launcher's Settings pill starts Settings with the settings role",
          settings == "1", f"log lines: {settings}")
    shot(vm, "05-settings")
    # The keyboard: Tab to the Pages group, Tab to the appearance picker, Right to
    # Light, Enter.
    for key in ("tab", "tab", "right"):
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
    sh(vm, "cp /tmp/sash.log /tmp/sash-desktop.log; systemctl stop sash-session; chvt 1")
    # Leave the guest as it was for the other scenarios: no kept settings (this run
    # chose Light) and no installed shell or Settings.
    sh(vm, f"rm -rf {STATE}; rm -f /usr/bin/sash-shell /usr/bin/sash-settings")
finally:
    vm.stop()
    print(f"\n{sum(ok for _, ok in results)} of {len(results)} checks passed")
