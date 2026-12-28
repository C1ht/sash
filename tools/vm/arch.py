# SPDX-License-Identifier: Apache-2.0
#
# Sash's Arch packages on a computer as a new user has it: Arch's own basic image in QEMU,
# with the oldest x86-64 processor there is. Follows docs/try-sash.md word for word, with a
# repository in a folder signed by a key made in the guest: installs, logs in on a text console,
# start-sash, saves passwords, updates from the version before while Sash runs, logs in
# through sash-dm, removes everything; then a computer where tools/install-sash.sh installed
# Sash goes over to the packages and back.
# Prints PASS/FAIL per check; pictures of the guest's own display go to OUTDIR. Nothing is
# shown on the host.
#
#   tools/vm/arch-iso.sh PACKAGES ~/.cache/sash/arch-packages/guest [BEFORE]
#   python3 -I tools/vm/arch.py ~/.cache/sash/arch-packages/guest [OUTDIR [PART...]]
#
# Without parts: every guest of RUNS (at the end), each on a new computer of its own with its
# folder in OUTDIR, SASH_VM_JOBS of them at the same time (3; 4 GB of memory each).
#
# The image (508 MB, once) is downloaded from Arch and checked. Pictures are of made-up
# content only.

import os
import re
import struct
import subprocess
import sys
import time
import urllib.request
import hashlib
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(ROOT, "tools", "vm"))
import vm as vmlib  # noqa: E402

# Pinned; the signature of this file was checked against the key in Arch's arch-boxes
# repository (2026-12-27).
IMAGE_VERSION = "20261215.640028"
IMAGE_NAME = f"Arch-Linux-x86_64-basic-{IMAGE_VERSION}.qcow2"
IMAGE_URL = f"https://geo.mirror.pkgbuild.com/images/v{IMAGE_VERSION}/{IMAGE_NAME}"
IMAGE_SHA256 = "88c9f42aeb42f14f851371cd64e49764fa470970c2397eb3ad89372a33308ae4"

HOME = os.path.abspath(sys.argv[1])
OUT = os.path.abspath(sys.argv[2]) if len(sys.argv) > 2 else os.path.join(HOME, "out")
ONLY = sys.argv[3:]
NAME = os.path.basename(OUT)
WORK = os.path.join(HOME, "work", NAME)
SNAPSHOT = re.search(r"^ARG SNAPSHOT=(.*)$",
                     open(os.path.join(ROOT, "packaging/arch/Containerfile")).read(), re.M)[1]
# The image's own person, with the password it is documented with.
WHO = "arch"
# What a terminal is told about its commands, by systemd and sudo.
NOISE = re.compile(r"\x1b\][^\x07\x1b]*(?:\x07|\x1b\\)|\x1b\[[0-9;?]*[a-zA-Z]")
PACKAGES = "http://127.0.0.1:8090"
SCRIPTS = "http://127.0.0.1:8091"
GITHUB = "https://raw.githubusercontent.com/C1ht/sash/main/tools"
PACMAN = "pacman --noconfirm --noprogressbar"
results = []
vm = None


def check(name, ok, detail=""):
    results.append((name, bool(ok)))
    print(f"{'PASS' if ok else 'FAIL'}  {name}  {detail}", flush=True)
    return ok


def run(command, timeout=60):
    return NOISE.sub("", vm.run(command, timeout)[0]).strip()


def works(command, name, timeout=900):
    out, status = vm.run(f"({command}) > /tmp/out 2>&1", timeout)
    return check(name, status == 0, "" if status == 0 else run("tail -n 12 /tmp/out"))


def as_user(command, timeout=60):
    """In the person's running session."""
    uid = run(f"id -u {WHO}")
    return run(f"runuser -u {WHO} -- env XDG_RUNTIME_DIR=/run/user/{uid} "
               f"DBUS_SESSION_BUS_ADDRESS=unix:path=/run/user/{uid}/bus {command}", timeout)


def until(what, seconds=20, every=0.3):
    end = time.monotonic() + seconds
    while not (got := what()) and time.monotonic() < end:
        time.sleep(every)
    return got


def picture():
    """What the guest's display shows now: width, height and its pixels."""
    path = os.path.join(WORK, "now.ppm")
    vm.screendump(path, "ppm")
    with open(path, "rb") as f:
        data = f.read()
    w, h = (int(n) for n in data.split(maxsplit=4)[1:3])
    return w, h, data[-3 * w * h:]


def drawn(left, top, right, bottom, share):
    """Sash's wallpaper is in the bottom right corner (never on a text console), and at least
    this share of the area (fractions of the display) is as light as the words on a dark
    wallpaper, or as dark as those on a light one."""
    w, h, pixels = picture()
    r, g, b = pixels[-3 * (4 * w + 5):][:3]
    if not (g > r + 8 and b > r + 8):
        return False
    points = [3 * (y * w + x) for y in range(int(top * h), int(bottom * h))
              for x in range(int(left * w), int(right * w))]
    if min(r, g, b) > 150:
        return sum(max(pixels[i:i + 3]) < 100 for i in points) > share * len(points)
    return sum(min(pixels[i:i + 3]) > 180 for i in points) > share * len(points)


def ribbons():
    """Which of Sash's two wallpapers shows, by its blue ribbon and the sky above: "dark",
    "light", or the two colours seen."""
    w, _, pixels = picture()
    blue, sky = (tuple(pixels[3 * (y * w + x):][:3]) for x, y in ((1426, 638), (1700, 120)))
    if max(sky) < 110 and blue[2] > blue[0] + 60:
        return "dark"
    if min(sky) > 215 and min(blue) > 160 and blue[2] > blue[0] + 15:
        return "light"
    return f"{blue} {sky}"


def bare(name):
    """What the desktop shows with every window put away, which come back after."""
    vm.keys("meta_l", "d")
    time.sleep(2)
    shot(name)
    got = ribbons()
    vm.keys("meta_l", "d")
    time.sleep(1.5)
    return got


def click(x, y):
    """At this pixel; the pointer goes back to its corner."""
    vm.pointer_abs(x, y, 1920, 1200)
    time.sleep(0.5)
    vm.button("left", True)
    time.sleep(0.1)
    vm.button("left", False)
    time.sleep(0.5)
    vm.pointer_abs(0, 0, 1920, 1200)


def state(name):
    return run(f"cat /home/{WHO}/.local/state/sash/{name} 2> /dev/null")


def write(name, text):
    """A file of the person's in their home, for them only."""
    path = f"/home/{WHO}/{name}"
    run(f"runuser -u {WHO} -- mkdir -p {os.path.dirname(path)}; printf '%b' '{text}' > {path}; "
        f"chown {WHO}: {path}; chmod 600 {path}")


def png(name, width, height, data):
    """Pixels as a picture in OUT."""
    rows = b"".join(b"\0" + data[3 * width * y:][:3 * width] for y in range(height))
    chunk = lambda kind, d: struct.pack(">I", len(d)) + kind + d + struct.pack(  # noqa: E731
        ">I", zlib.crc32(kind + d))
    with open(os.path.join(OUT, f"{name}.png"), "wb") as f:
        f.write(b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(
            ">IIBBBBB", width, height, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(rows))
            + chunk(b"IEND", b""))


def dock_drawn():
    """The lower middle, where the dock and its clock are."""
    return drawn(0.35, 0.92, 0.65, 0.99, 0.005)


def clock_drawn():
    """The login screen's big clock."""
    return drawn(0.42, 0.13, 0.58, 0.225, 0.1)


def shot(name):
    vm.screendump(os.path.join(OUT, f"{name}.png"))


def pid(program):
    return run(f"pgrep -u {WHO} -x {program} | head -n 1")


def running(program):
    """What a process runs: its version is not in it, so the file's checksum."""
    return run(f"sha256sum < /proc/{pid(program)}/exe")


def image():
    path = os.path.join(HOME, IMAGE_NAME)
    if not os.path.exists(path):
        print(f"downloading {IMAGE_URL} (508 MB)")
        urllib.request.urlretrieve(IMAGE_URL, path + ".part")
        os.replace(path + ".part", path)
    with open(path, "rb") as f:
        if hashlib.file_digest(f, "sha256").hexdigest() != IMAGE_SHA256:
            sys.exit(f"{path} does not match its checksum; delete it")
    return path


def log_in_on_the_serial_line():
    vm.write("\r")
    vm.read_until("login: ", 300)
    vm.write(f"{WHO}\r")
    vm.read_until("assword: ", 30)
    vm.write(f"{WHO}\r")
    vm.read_until(r"\$ ", 60)
    vm.write("exec sudo env -i TERM=dumb HOME=/root PATH=/usr/bin PS1='# ' "
             "bash --norc --noprofile\r")
    time.sleep(2)
    vm.run("set +m; stty -echo cols 200; bind 'set enable-bracketed-paste off'")


def offer(folder):
    """The repository as tools/release.sh leaves it: every package and both lists signed."""
    run("[ -d /root/key ] || { mkdir -m 700 /root/key; gpg --homedir /root/key -q --batch "
        "--passphrase '' --quick-gen-key 'THROWAWAY GUEST KEY' ed25519 sign 1d; }", 60)
    out, status = vm.run(
        "rm -rf /srv/sash && mkdir -p /srv/sash/x86_64 && cd /srv/sash/x86_64 && "
        f"cp /mnt/sash/{folder}/*.zst . && repo-add -q sash.db.tar.zst *.zst && "
        "for f in *.pkg.tar.zst sash.db sash.files; do gpg --homedir /root/key -q --batch "
        "--no-armor --detach-sign $f || exit 1; done; "
        "gpg --homedir /root/key --export > /srv/sash/sash.gpg; cd /", 180)
    if status != 0:
        sys.exit(f"no repository in the guest: {NOISE.sub('', out)}")


def fingerprint():
    return run("gpg --homedir /root/key --with-colons --list-keys 2> /dev/null | "
               "awk -F: '$1 == \"fpr\" { print $10; exit }'")


def page(section):
    """Runs the commands of one part of docs/try-sash.md as the person, as the page has them;
    only the questions are answered for it, always with yes."""
    text = open(os.path.join(ROOT, "docs/try-sash.md")).read()
    text = text.replace("FINGERPRINT", fingerprint()).replace("ADDRESS", PACKAGES).replace(GITHUB, SCRIPTS)
    part = re.search(rf"^## {section}\..*?(?=^## |\Z)", text, re.M | re.S)[0]
    for block in re.findall(r"^```sh\n(.*?)^```", part, re.M | re.S):
        for line in block.splitlines():
            typed = line.replace("'", "'\\''")
            works(f"cd /home/{WHO} && yes yes 2> /dev/null | runuser -u {WHO} -- "
                  f"env HOME=/home/{WHO} USER={WHO} bash -c '{typed}'", f"page {section}: {line}")


def serve():
    """Two small web servers: the packages', and in GitHub's place the script, which has the
    fingerprint of the guest's throwaway key."""
    works(f"{PACMAN} -S --needed python-gobject libsecret", "for the test only: python, secret-tool")
    run(f"mkdir -p /srv/github && sed 's/^FINGERPRINT=.*/FINGERPRINT={fingerprint()}/' "
        "/mnt/sash/tree/tools/get-sash.sh > /srv/github/get-sash.sh")
    for folder, address in (("sash", PACKAGES), ("github", SCRIPTS)):
        run(f"systemd-run --unit=serve-{folder} python3 -m http.server "
            f"-d /srv/{folder} {address.rsplit(':', 1)[1]}")
    check("both web servers answer", until(lambda: "ok" in run(
        f"curl -fso /dev/null {PACKAGES}/sash.gpg && curl -fso /dev/null {SCRIPTS}/get-sash.sh "
        "&& echo ok"), 10))


def start_sash():
    """Types it on terminal 3, logging in there the first time."""
    vm.keys("ctrl", "alt", "f3")
    time.sleep(2)
    if f"{WHO}" not in run("ps -o user= -t tty3"):
        for word in (WHO, WHO):
            vm.type_text(word + "\n")
            time.sleep(2)
    vm.type_text("start-sash\n")


def desktop(name, there=None):
    ok = until(lambda: pid("sash-wm") and pid("sash-shell") and (there or dock_drawn)(), 45)
    time.sleep(3)
    shot(name)
    return ok


def log_out():
    vm.keys("meta_l", "shift", "e")
    return until(lambda: not pid("sash-wm") and not pid("sash-shell"), 20)


def set_up():
    global vm
    os.makedirs(WORK, exist_ok=True)
    os.makedirs(OUT, exist_ok=True)
    for name in ("guest.qcow2", "OVMF_VARS.4m.fd"):
        if os.path.exists(os.path.join(WORK, name)):
            os.remove(os.path.join(WORK, name))
    vm = vmlib.VM(WORK, image(), os.path.join(HOME, "arch.iso"), size="40G",
                  credentials=("getty.ttys.serial=ttyS0",), sockets=f"sash-vm/{NAME}")
    vm.start()
    log_in_on_the_serial_line()
    run("until systemctl is-active -q pacman-init; do sleep 1; done", 120)
    run(f"echo 'Server = https://archive.archlinux.org/repos/{SNAPSHOT}/$repo/os/$arch' "
        "> /etc/pacman.d/mirrorlist")
    run("mkdir -p /mnt/sash && mount -o ro /dev/sr0 /mnt/sash")
    # What is on the disc is not downloaded; the archive can be slow.
    run("sed -i '/^\\[options\\]/a CacheDir = /var/cache/pacman/pkg/\\nCacheDir = /mnt/sash/cache/"
        "\\nDisableDownloadTimeout' /etc/pacman.conf")
    works(f"{PACMAN} -Syyuu", "Arch as of the day the packages were built against", 1800)
    vm.write("systemctl reboot\n")
    log_in_on_the_serial_line()
    run("mkdir -p /mnt/sash && mount -o ro /dev/sr0 /mnt/sash")
    print("guest:", run("uname -r"), run("pacman -Q glibc systemd | paste -sd' '"), flush=True)


def install_before():
    install("first")


def by_hand():
    install(section=7)
    check("nothing started polkit's helper", run(HELPER) == "inactive", run(HELPER))


def install(folder="own", section=1):
    offer(folder)
    serve()
    enabled = "find /etc/systemd -type l | sort"
    before = run(enabled)
    page(section)
    if run("pacman -Qq sash-desktop 2> /dev/null") != "sash-desktop":
        sys.exit("Sash is not installed: nothing more to try")
    print("     ", run("grep ^Total /tmp/out | tr -s ' ' | paste -sd' '"))
    got = run("pacman -Qq | grep -E '^(sash|oo7|keepassxc|kwallet|gnome-keyring|pipewire-pulse)' "
              "| paste -sd' '").split()
    check("all but the login screen, one keyring, PulseAudio's sound",
          len(got) == 12 and "sash-keyring" in got and "sash-dm" not in got and "oo7" in got
          and "pipewire-pulse" in got, " ".join(got))
    new = set(run(enabled).split()) - set(before.split())
    check("nothing of Sash's was switched on", not any("sash" in n or "polkit" in n for n in new),
          "by other packages: " + " ".join(sorted(os.path.basename(n) for n in new)))


def first_start():
    start_sash()
    check("start-sash on a text console brings the desktop", desktop("01-first-start"))
    check("the session belongs to the desktop", "active" == as_user(
        "systemctl --user is-active sash-session.target"))
    units = as_user("systemctl --user is-active pipewire.socket pipewire-pulse.socket wireplumber")
    check("sound runs", units.split() == ["active"] * 3, units.replace("\n", " "))
    names = as_user("busctl --user list --no-legend --acquired")
    for name in ("org.freedesktop.Notifications", "org.freedesktop.impl.portal.desktop.sash"):
        check(f"on the session bus: {name}", name in names)
    check("a keyring answers when asked", "org.freedesktop.Secret.Service" in as_user(
        "busctl --user introspect org.freedesktop.secrets /org/freedesktop/secrets", 30))
    vm.keys("meta_l", "ret")
    check("Super+Enter opens the Terminal", until(lambda: pid("sash-terminal"), 15))
    time.sleep(2)
    vm.type_text("start-sash\n")
    time.sleep(1.5)
    shot("02-terminal")
    vm.keys("meta_l", "spc")
    time.sleep(1.5)
    shot("03-launcher")
    vm.type_text("settings\n")
    check("Settings opens from the launcher", until(lambda: pid("sash-settings"), 15))
    time.sleep(2)
    shot("04-settings")


FOUR = ["sash-files", "sash-terminal", "sash-settings", "sash-software"]
# Settings beside a Terminal, as first_start leaves them: "Light" and "Dark" under Theme.
LIGHT, DARK = (1246, 337), (1460, 337)


def browser():
    """Before the first start: an app that opens web pages, made up."""
    run("printf '[Desktop Entry]\\nType=Application\\nName=Yonder\\nExec=true\\n"
        "MimeType=x-scheme-handler/https;\\n' > /usr/share/applications/yonder.desktop")


def kept_look():
    return " ".join(state("settings").split()[:2])


def pins():
    return [line.removesuffix(".desktop") for line in state("pinned").split()]


def locked(name, appearance):
    """Locks, looks, and comes back in with the password."""
    vm.keys("meta_l", "d")
    time.sleep(1)
    vm.keys("meta_l", "l")
    time.sleep(3)
    shot(name)
    check(f"{appearance}: the lock screen has the dark ribbons", ribbons() == "dark" and
          clock_drawn(), ribbons())
    vm.keys("spc")
    time.sleep(1)
    vm.type_text(f"{WHO}\n")
    check(f"{appearance}: the password unlocks", until(lambda: not clock_drawn() and dock_drawn()
          and ribbons() == appearance, 15), ribbons())
    vm.keys("meta_l", "d")
    time.sleep(1.5)


def status_is_dark():
    """The network's, sound's and power's icons, with five apps in the dock."""
    w, _, pixels = picture()
    return any(max(pixels[3 * (y * w + x):][:3]) < 110
               for y in range(1128, 1166) for x in range(1088, 1130))


def new_look():
    """What a new person sees, who chose nothing (after first_start)."""
    check("the dock's first apps, and the browser", pins() == [*FOUR, "yonder"], pins())
    check("the desktop has the dark ribbons", (got := bare("40-dark-desktop")) == "dark", got)
    locked("41-dark-lock", "dark")
    wm, shell = pid("sash-wm"), pid("sash-shell")
    click(*LIGHT)
    check("Settings: Light is kept", until(lambda: "appearance=light" in state("settings"), 10),
          kept_look())
    time.sleep(2)
    shot("42-light-settings")
    check("the dock's status icons are dark on the light dock", status_is_dark())
    until(status_is_dark, 75, 1)
    shot("42-light-settings-later")
    check("or are a minute later", status_is_dark())
    check("at once the light ribbons", (got := bare("43-light-desktop")) == "light", got)
    locked("44-light-lock", "light")
    click(*DARK)
    check("Settings: Dark is kept", until(lambda: "appearance=dark" in state("settings"), 10),
          kept_look())
    time.sleep(2)
    check("and the dark ones again", (got := bare("45-dark-again")) == "dark", got)
    check("nothing was started again for it", (wm, shell) == (pid("sash-wm"), pid("sash-shell")))


def unchanged():
    """After the update: somebody of the version before who chose nothing."""
    check("the ribbons came with the update", (got := bare("46-updated-desktop")) == "dark", got)
    print("      the dock now:", *pins(), flush=True)


# A person of the version before with choices of their own.
CHOICES = {
    ".local/state/sash/pinned": "sash-calculator.desktop\\nsash-files.desktop\\n",
    ".local/state/sash/launcher": "app\\tsash-calendar.desktop\\napp\\tsash-files.desktop\\n",
    ".local/share/sash/calendar/mine.ics":
        "BEGIN:VCALENDAR\\r\\nVERSION:2.0\\r\\nPRODID:-//made up//EN\\r\\nX-WR-CALNAME:Mine\\r\\n"
        "BEGIN:VEVENT\\r\\nUID:one@made.up\\r\\nDTSTAMP:20261201T100000Z\\r\\n"
        "DTSTART:20261224T180000\\r\\nDTEND:20261224T200000\\r\\nSUMMARY:Made up\\r\\n"
        "END:VEVENT\\r\\nEND:VCALENDAR\\r\\n",
}


def theirs():
    """The person's own files of Sash's by checksum, but for the logs."""
    lines = run(f"cd /home/{WHO} && find .local/state/sash .local/share/sash -type f "
                "-not -path '*/logs/*' -exec sha256sum {} + | sort -k2").splitlines()
    return {line.split(maxsplit=1)[1]: line.split()[0] for line in lines}


def orange():
    """Their own wallpaper shows."""
    w, _, pixels = picture()
    return all(abs(a - b) < 12 for x, y in ((1426, 638), (1700, 120)) for a, b in zip(
        pixels[3 * (y * w + x):][:3], (200, 110, 40)))


def choices():
    """In the version before (after first_start): light and an accent in Settings; then, out
    of Sash, a wallpaper of their own, pins, the launcher and a calendar. A saved password."""
    global settings_before, theirs_before, kept_password
    click(*LIGHT)
    time.sleep(1)
    click(1298, 418)
    check("before: chosen in Settings", until(lambda: "appearance=light" in state("settings")
          and "accent=blue" in state("settings"), 10), kept_look())
    log_out()
    run("python3 - << 'E'\nimport struct, zlib\n"
        "c = lambda k, d: struct.pack('>I', len(d)) + k + d + struct.pack('>I', zlib.crc32(k + d))\n"
        f"open('/home/{WHO}/orange.png', 'wb').write(b'\\x89PNG\\r\\n\\x1a\\n' "
        "+ c(b'IHDR', struct.pack('>IIBBBBB', 1920, 1200, 8, 2, 0, 0, 0)) "
        "+ c(b'IDAT', zlib.compress((b'\\0' + bytes((200, 110, 40)) * 1920) * 1200)) + c(b'IEND', b''))\nE\ntrue")
    run(f"chown {WHO}: /home/{WHO}/orange.png; "
        f"echo wallpaper=/home/{WHO}/orange.png >> /home/{WHO}/.local/state/sash/settings")
    for name, text in CHOICES.items():
        write(name, text)
    start_sash()
    check("before: their desktop", until(lambda: pid("sash-shell") and orange(), 45))
    time.sleep(3)
    shot("50-before-the-update")
    ask(STORE, "store")
    shot("51-before-a-password")
    vm.type_text("blueberry\n")
    kept_password = answer("store", 5).startswith("0")
    print("      a password saved in the version before:", answer("store", 1), flush=True)
    vm.keys("esc")
    settings_before, theirs_before = state("settings"), theirs()


def kept():
    """After the update and a new login: all of it is as it was."""
    now = theirs()
    lost = sorted(set(theirs_before) - set(now))
    check("no file of theirs is gone", not lost, lost)
    print("      changed:", *(n for n in theirs_before if now.get(n) != theirs_before[n]),
          "/ new:", *(set(now) - set(theirs_before)), flush=True)
    for name in CHOICES:
        check(f"as it was: {name}", now.get(name) == theirs_before.get(name))
    check("as they were: the settings", set(settings_before.splitlines())
          <= set(state("settings").splitlines()), kept_look())
    check("their wallpaper and pins, not the new ones", orange())
    shot("53-their-desktop")
    vm.keys("meta_l", "l")
    time.sleep(3)
    shot("54-their-lock-screen")
    vm.keys("spc")
    time.sleep(1)
    vm.type_text(f"{WHO}\n")
    time.sleep(4)


def kept_after():
    """A login after every other one has ended, so the keyring is closed."""
    read_at_login()
    log_in_anew("52-their-next-login", drawn=orange)
    if kept_password:
        asked_at_login("52-their-next-login")
    kept()
    log_out()


def ask(command, name, terminal=False):
    """A command as a person's app: from the launcher, or typed in the Terminal. (Not from
    here: oo7 asks in a window only when the program's own login is a desktop's.)"""
    run("printf '[Desktop Entry]\\nType=Application\\nName=Zebra\\nExec=zebra\\n' "
        "> /usr/share/applications/zebra.desktop")
    run(f"rm -f /tmp/{name} /tmp/{name}.out; printf '%s\\n' '#!/bin/sh' "
        f"'printf \"made up\" | {command} > /tmp/{name}.out 2>&1' "
        f"'echo $? $(cat /tmp/{name}.out) > /tmp/{name}' > /usr/local/bin/zebra; "
        "chmod 755 /usr/local/bin/zebra")
    vm.keys("meta_l", "ret" if terminal else "spc")
    time.sleep(2.5)
    vm.type_text("zebra\n")
    time.sleep(4)


def answer(name, seconds=10):
    return until(lambda: run(f"cat /tmp/{name} 2> /dev/null"), seconds) or "no answer"


STORE, READ = "secret-tool store --label=Made-up made up", "secret-tool lookup made up"
# What an app may do that opens the keyring first, with libsecret as most have it.
UNLOCK = "python3 /usr/local/bin/unlock.py"
UNLOCK_PY = """import gi
gi.require_version("Secret", "1")
from gi.repository import Secret
keeper = Secret.Service.get_sync(0)
keyring = Secret.Collection.for_alias_sync(keeper, "default", 0)
print("opened", keeper.unlock_sync([keyring])[0])
"""


def log_in_anew(name, drawn=None):
    """Out of every login, this serial line's too, and in again with start-sash: what keeps the
    passwords ends with the last one."""
    log_out()
    was = as_user("busctl --user status org.freedesktop.secrets | sed -n 's/^PID=//p'")
    vm.write(f"loginctl terminate-user {WHO}\n")
    time.sleep(15)
    log_in_on_the_serial_line()
    check(f"{name}: logged out for good, the keyring's program has ended",
          was not in ("", "0") and not run(f"ls -d /proc/{was} 2> /dev/null"), was)
    run("rm -f /tmp/auto")
    start_sash()
    desktop(name, drawn)


def read_at_login():
    """An app of the person's that starts with the desktop and reads what was saved."""
    run("printf '[Desktop Entry]\\nType=Application\\nName=Quagga\\nExec=quagga\\n' "
        "> /etc/xdg/autostart/quagga.desktop")
    run(f"printf '%s\\n' '#!/bin/sh' '{READ} > /tmp/auto.out 2>&1' "
        "'echo $? $(cat /tmp/auto.out) > /tmp/auto' > /usr/local/bin/quagga; "
        "chmod 755 /usr/local/bin/quagga")


def session_type():
    """logind's, of the person's session on the console Sash is started on."""
    return run("for s in $(loginctl list-sessions --no-legend | awk '{print $1}'); do "
               "[ \"$(loginctl show-session $s -P TTY)\" != tty3 ] || "
               "loginctl show-session $s -P Type; done")


def asked_at_login(name):
    """After a new login Sash asks by itself; a wrong password, then the right one."""
    check(f"{name}: Sash asks at the login, and the startup app waits",
          answer("auto", 5) == "no answer", answer("auto", 1))
    shot(f"{name}-asked")
    vm.type_text("wrong\n")
    time.sleep(3)
    shot(f"{name}-wrong")
    check(f"{name}: a wrong password is asked again", answer("auto", 1) == "no answer",
          answer("auto", 1))
    vm.type_text("blueberry\n")
    check(f"{name}: the right one, and the startup app finds what was saved",
          answer("auto") == "0 made up", answer("auto", 1))
    time.sleep(1)
    shot(f"{name}-open")
    ask(READ, "read")
    check(f"{name}: and so does an app opened later", answer("read") == "0 made up",
          answer("read", 1))


def keyring():
    """oo7 as a beginner meets it: nothing switched on, no login screen that opens it."""
    unit = as_user("systemctl --user show -p ActiveState,UnitFileState oo7-daemon")
    check("Sash started oo7, nothing enabled it", "ActiveState=active" in unit
          and "UnitFileState=disabled" in unit, unit.replace("\n", " "))
    check("logind has the session as a desktop's", session_type() == "wayland", session_type())
    ask(STORE, "store")
    shot("20-the-first-password")
    check("the first password an app saves waits for the person", answer("store", 1) == "no answer",
          answer("store", 1))
    vm.type_text("blueberry\n")
    time.sleep(1)
    check("one is chosen by typing it twice", answer("store", 1) == "no answer", answer("store", 1))
    vm.type_text("blueberry\n")
    check("then it is saved", answer("store").startswith("0"), answer("store", 1))
    shot("21-saved")
    ask(READ, "read", terminal=True)
    check("read again with no question, from the Terminal", answer("read") == "0 made up",
          answer("read", 1))
    log_out()
    check("after Sash the console is a console again", session_type() == "tty", session_type())
    print("      left in the user's systemd:", as_user("systemctl --user show-environment "
          "| grep -E '^(WAYLAND_DISPLAY|DISPLAY|XDG_CURRENT_DESKTOP|XDG_SESSION_TYPE)=' "
          "| paste -sd' '"), flush=True)
    read_at_login()
    log_in_anew("22-next-login")
    asked_at_login("22-next-login")

    log_in_anew("23-no-answer")
    begun = time.monotonic()
    check("the question stays, the startup app waits", answer("auto", 20) == "no answer")
    came = answer("auto", 75)
    check("a person who does not answer still gets it", came != "no answer",
          f"{came}, {time.monotonic() - begun:.0f} s later")
    shot("23-no-answer-later")
    vm.keys("esc")

    log_in_anew("24-cancel")
    vm.keys("esc")
    check("Cancel: the startup app comes at once", answer("auto", 5) != "no answer",
          answer("auto", 1))
    time.sleep(5)
    shot("24-cancel-later")
    # oo7 0.7.3 hides what a closed keyring has (its issue 614) and, after a Cancel, cannot
    # open it until it is started again (748): said here, not failed.
    ask(READ, "read")
    print("      reading after a Cancel:", answer("read", 1), flush=True)
    vm.keys("esc")
    run("cat > /usr/local/bin/unlock.py << 'E'\n" + UNLOCK_PY + "E\ntrue")
    ask(UNLOCK, "open")
    shot("25-an-app-after-the-cancel")
    print("      an app that opens it after a Cancel:", answer("open", 1), flush=True)
    vm.keys("esc")


def gnome():
    """gnome-keyring and no oo7, with nothing saved yet."""
    log_out()
    works(f"{PACMAN} -S --needed --asdeps gnome-keyring && {PACMAN} -Rdd oo7",
          "gnome-keyring in oo7's place")
    run(f"rm -rf /home/{WHO}/.local/share/keyrings")
    read_at_login()
    vm.write(f"loginctl terminate-user {WHO}\n")
    time.sleep(15)
    log_in_on_the_serial_line()
    start_sash()
    desktop("30-gnome-first-login")
    ask(STORE, "store")
    shot("30-gnome-first-password")
    vm.type_text("blueberry\n")
    time.sleep(1)
    vm.type_text("blueberry\n")
    check("gnome-keyring: a password is chosen, and one is saved", answer("store").startswith("0"),
          answer("store", 1))
    shot("30-gnome-saved")
    log_in_anew("31-gnome-next-login")
    asked_at_login("31-gnome-next-login")
    log_in_anew("32-gnome-cancel")
    vm.keys("esc")
    # The app then asks gnome-keyring itself, which asks the person in its own words.
    check("gnome-keyring, Cancel: the startup app comes",
          until(lambda: run("pgrep -x quagga"), 5))
    time.sleep(5)
    shot("32-gnome-cancel-later")
    vm.keys("esc")
    said = answer("auto", 10)
    check("and a Cancel there is its answer", said not in ("no answer", "0 made up"), said)
    log_out()
    works(f"{PACMAN} -S --asexplicit oo7 && {PACMAN} -Rns gnome-keyring", "oo7 back in its place")
    run(f"rm -rf /home/{WHO}/.local/share/keyrings")
    vm.write(f"loginctl terminate-user {WHO}\n")
    time.sleep(15)
    log_in_on_the_serial_line()
    start_sash()
    desktop("33-oo7-again")


def update(there=None):
    """While Sash runs, as pacman -Syu in its Terminal would."""
    there = there or dock_drawn
    print("      from", run("pacman -Q sash-core"), flush=True)
    wm, shell = pid("sash-wm"), pid("sash-shell")
    was = running("sash-shell")
    offer("next")
    page(4)
    versions = run("pacman -Q | grep ^sash | awk '{print $2}' | sort -u")
    check("all of it in one new version", len(versions.split()) == 1, versions)
    check("the dock takes the new version by itself", until(
        lambda: pid("sash-shell") not in ("", shell) and running("sash-shell") != was, 20))
    time.sleep(2)
    shot("05-after-the-update")
    check("the desktop stays up, on the old sash-wm until the next login",
          pid("sash-wm") == wm and "(deleted)" in run(f"readlink /proc/{wm}/exe")
          and there())
    check("logging out", log_out())
    start_sash()
    check("start-sash again, now the new version", desktop("06-next-login", there)
          and running("sash-wm") == run("sha256sum < /usr/bin/sash-wm"))


def update_with_choices():
    update(orange)


def try_login_screen():
    """As in docs/sash-dm.md: by hand, nothing is switched on."""
    run("systemd-run --unit=sash-dm-try --collect -p KillMode=mixed -p TimeoutStopSec=30 "
        "-p KeyringMode=shared /usr/bin/sash-dm --vt 8")
    check("the login screen shows", until(
        lambda: "sash-greeter" in run("ps -eo comm") and clock_drawn(), 30))
    time.sleep(2)


def slide(name):
    """Logs in at the login screen into the light appearance and follows a column at the left
    edge: the dark picture's, then less of it, then none (its green is never as light)."""
    until(lambda: int(run("date +%S").lstrip("0") or 0) < 40, 30, 1)
    vm.keys("spc")
    time.sleep(0.7)
    vm.type_text(f"{WHO}\n")
    frames, black, end = [], [], time.monotonic() + 25
    while time.monotonic() < end:
        w, h, data = picture()
        if sum(b < 8 for b in data[::997]) > 0.95 * len(data[::997]):
            black.append((time.monotonic(), w, h, data))
            continue
        rows = 0
        while rows < h and data[3 * (rows * w + 14) + 1] < 150:
            rows += 1
        frames.append((time.monotonic(), rows, data))
        if rows == 0 and sum(f[1] == 0 for f in frames) > 10:
            break
    heights = [f[1] for f in frames]
    print("      rows of the dark picture:", re.sub(r"(\b\d+\b)( \1\b)+", r"\1 ..",
                                                  " ".join(map(str, heights))), flush=True)
    whole, moving = [f for f in frames if f[1] == h], [f for f in frames if 0 < f[1] < h]
    check(f"{name}: the dark picture is seen rising off the light desktop", moving,
          f"{len(moving)} pictures")
    check(f"{name}: it only rises, and is gone", heights == sorted(heights, reverse=True)
          and heights[-1] == 0)
    gone = next((f[0] for f in frames if f[1] < h), frames[-1][0])
    check(f"{name}: no black picture in between", not black,
          f"{len(frames) + len(black)} pictures; black, ms before the rise: "
          f"{[round((gone - f[0]) * 1000) for f in black]}")
    for i, f in enumerate(black[:2]):
        png(f"{name}-black-{i}", *f[1:])
    print(run(f"grep -ahE 'taking the display|off first|start-up' /home/{WHO}/.local/state/sash/logs/session.log "
              "| cut -c1-230"), flush=True)
    print(run("journalctl -b -o short-precise --no-pager -t sash-dm -t sash-dm-session "
              "-u sash-dm-try | grep -aE 'sash-(dm|greeter): |start-up|taking the display|off first' "
              "| tail -n 14 | cut -c1-190"), flush=True)
    if whole and moving:
        stood = whole[-1][2]
        off = [max(abs(a - b) for y in range(0, rows, 7) for a, b in zip(
            data[3 * (y * w + 14):][:3], stood[3 * ((y + h - rows) * w + 14):][:3]))
            for _, rows, data in moving]
        check(f"{name}: what rises is what the login screen showed", max(off) <= 4, off)
        png(f"{name}-stood", w, h, stood)
        for i, f in enumerate(moving[:4]):
            png(f"{name}-rising-{i}", w, h, f[2])
    check(f"{name}: the light desktop", desktop(f"{name}-desktop") and ribbons() == "light",
          ribbons())


def light_login():
    """sash-dm into the light appearance, for somebody whose first desktop it is, and again
    when their shell has shared what the login screen should look like."""
    works(f"{PACMAN} -S sash-dm", "pacman -S sash-dm")
    write(".local/state/sash/settings", "appearance=light\\n")
    run(f"chmod 700 /home/{WHO}/.local/state/sash; chown -R {WHO}: /home/{WHO}/.local")
    try_login_screen()
    shot("60-login-screen")
    check("the login screen has the dark ribbons", ribbons() == "dark", ribbons())
    slide("61-first")
    check("the dock's first apps, with no browser", pins() == FOUR, pins())
    check("logging out goes back to the login screen",
          log_out() and until(lambda: "sash-greeter" in run("ps -eo comm") and clock_drawn(), 20))
    time.sleep(2)
    shot("62-login-screen-again")
    check("still the dark ribbons", ribbons() == "dark", ribbons())
    slide("63-again")
    log_out()
    run("systemctl stop sash-dm-try", 60)
    vm.keys("ctrl", "alt", "f3")


def login_screen():
    """The optional package, started by hand as in docs/sash-dm.md; nothing is switched on."""
    log_out()
    works(f"{PACMAN} -S sash-dm", "pacman -S sash-dm")
    check("installing the login screen does not switch it on",
          run("systemctl is-enabled sash-dm") == "disabled")
    # A new person's keyring, not the one made before with another password.
    run(f"systemctl stop user@$(id -u {WHO}); rm -rf /home/{WHO}/.local/share/keyrings", 60)
    try_login_screen()
    shot("07-login-screen")
    vm.keys("spc")
    time.sleep(0.7)
    vm.type_text(f"{WHO}\n")
    check("logging in there brings the desktop", desktop("08-through-sash-dm"),
          run("cat /sys/class/tty/tty0/active"))
    ask(STORE, "store")
    shot("27-a-password-after-sash-dm")
    check("a login there opens the keyring: a password is saved with no question",
          answer("store", 5).startswith("0"), answer("store", 1))
    vm.keys("esc")
    check("logging out goes back to the login screen",
          log_out() and until(lambda: "sash-greeter" in run("ps -eo comm"), 20),
          run("ps -eo user,comm | grep sash | paste -sd,"))
    # Again, with a keyring that was closed in between: the login's password opens it.
    read_at_login()
    run(f"systemctl stop user@$(id -u {WHO}); rm -f /tmp/auto", 60)
    until(clock_drawn, 20)
    time.sleep(2)
    vm.keys("spc")
    time.sleep(0.7)
    vm.type_text(f"{WHO}\n")
    desktop("28-sash-dm-next-login")
    check("the next login there: the startup app reads it with no question",
          answer("auto", 10) == "0 made up", answer("auto", 1))
    log_out()
    run("systemctl stop sash-dm-try", 60)
    works(f"{PACMAN} -Rns sash-dm", "removing the login screen")
    vm.keys("ctrl", "alt", "f3")


def remove():
    log_out()
    page(6)
    check("no Sash package is left", run("pacman -Qq | grep ^sash") == "")
    print("      left:", run("find /etc /usr /var/lib -path /var/lib/pacman -prune -o "
                             "-name '*sash*' -print | paste -sd' '"))
    check("start-sash is gone and the person's files are not", run(
        f"command -v start-sash; ls -d /home/{WHO}/.local/state/sash").endswith("state/sash"))


def files():
    """Every file of Sash's on the disk: name, mode, owner and content."""
    return run("find /etc /usr -path '*[sS]ash*' -type f -printf '%p %m %u ' "
               "-exec sha256sum {} ';' | sort | sha256sum", 120)


def switch():
    """The owner's computer: from tools/install-sash.sh to the packages, and back."""
    user = f"runuser -u {WHO} -- env HOME=/home/{WHO}"
    needs = "bsdtar -xOf {} .PKGINFO | sed -n 's/^depend = //p'"
    works("for p in /mnt/sash/own/*.zst; do " + needs.format("$p") + "; done | grep -v ^sash | "
          f"sort -u | {PACMAN} -S --needed --asexplicit oo7 -", "what Sash needs is there")
    run("mkdir -p /tmp/stub; printf '#!/bin/sh\\n' > /tmp/stub/cargo; chmod 755 /tmp/stub/cargo; "
        "mkdir -p /etc/ananicy.d")
    script = f"cd /mnt/sash/tree && {user} PATH=/tmp/stub:/usr/bin tools/install-sash.sh"
    works(script, "tools/install-sash.sh installs Sash as before")
    before = files()
    start_sash()
    if not check("a session runs", desktop("09-before-the-switch")):
        return
    wm, shell = pid("sash-wm"), pid("sash-shell")
    vm.run(f"{PACMAN} -U /mnt/sash/own/*.zst > /tmp/refused 2>&1", 300)
    check("pacman refuses to write over those files",
          "exists in filesystem" in run("tail -n 200 /tmp/refused") and before == files())
    tool = f"cd /mnt/sash/tree && {user} tools/switch-to-packages.sh"
    print(run(f"{tool} /mnt/sash/own | grep -v '^  /usr/share/themes'"), flush=True)
    check("looking changes nothing", before == files()
          and run("pacman -Qq | grep ^sash") == "")
    works(f"{tool} --install /mnt/sash/own --noconfirm --noprogressbar", "the switch to the packages")
    check("every program is a package's now", run(
        "pacman -Qqo /usr/bin/sash-* /usr/bin/start-sash > /dev/null 2>&1; echo $?") == "0")
    altered = run("pacman -Qkk $(pacman -Qq | grep ^sash) 2>&1 | grep -v ' 0 altered files'")
    check("and every file is the package's", altered == "", altered)
    check("the login screen came along, still not switched on",
          run("systemctl is-enabled sash-dm") == "disabled")
    check("the running desktop stays", pid("sash-wm") == wm and dock_drawn(),
          f"shell {shell} -> {pid('sash-shell')}")
    refused = run(f"{script} 2>&1 | head -n 1")
    check("install-sash.sh now refuses", "installed from packages" in refused, refused)
    log_out()
    start_sash()
    check("the next login, from the packages", desktop("10-after-the-switch"))
    works(f"{tool} --back --noconfirm --noprogressbar", "and back")
    check("exactly the files from before", before == files()
          and run("pacman -Qq | grep ^sash") == "")
    log_out()
    start_sash()
    check("the login after that", desktop("11-back-again"))
    check("logging out", log_out())
    works(script, "install-sash.sh works again")


# "Update everything" in Settings, alone on the display; "Check again" while there is no other.
EVERYTHING, AGAIN = (1307, 197), (1328, 197)


HELPER = "systemctl is-active polkit-agent-helper.socket"
UNIT = "systemctl show sash-update -p ActiveState --value"


def asked():
    """polkit's helper runs for as long as the prompt waits for a password."""
    return run("systemctl list-units --no-legend --plain --state=activating,active "
               "'polkit-agent-helper@*.service'")


def updates(name, wait=8):
    """Settings > Updates, opened anew from the launcher."""
    run("kill $(pidof sash-settings sash-terminal) 2> /dev/null")
    time.sleep(1)
    vm.keys("meta_l", "spc")
    time.sleep(1.5)
    vm.type_text("updates")
    time.sleep(1.5)
    vm.type_text("\n")
    time.sleep(wait)
    shot(name)


def press(name):
    """The button, and the password where it is asked for (polkit remembers it a while)."""
    click(*EVERYTHING)
    time.sleep(3)
    shot(name)
    if run(UNIT) != "activating" and asked():
        vm.type_text(f"{WHO}\n")


def only_login():
    """As if the desktop's login were the first one: the serial line's is older, and a login
    beside it makes logind choose again."""
    vm.keys("ctrl", "alt", "f4")
    time.sleep(3)
    for word in (WHO, WHO, "exit"):
        vm.type_text(word + "\n")
        time.sleep(2)
    vm.keys("ctrl", "alt", "f3")
    time.sleep(3)


def restart():
    vm.write("systemctl reboot\n")
    log_in_on_the_serial_line()
    run("mkdir -p /mnt/sash && mount -o ro /dev/sr0 /mnt/sash; "
        "[ ! -d /srv/sash ] || systemd-run --unit=serve-sash python3 -m http.server "
        "-d /srv/sash 8090")


def settings_update():
    """The button's own path, and what the page says when something is in the way."""
    # As an ordinary computer is: the person in wheel, polkit there since the start, and the
    # desktop's login the first one (the serial line's is older: a login beside it makes logind
    # choose again).
    run(f"usermod -aG wheel {WHO}")
    restart()
    repository = "systemd-run --unit=serve-sash python3 -m http.server -d /srv/sash 8090"
    start_sash()
    check("the desktop after a restart", desktop("20-restarted"))
    # As with tools/install-sash.sh, which only says what is missing.
    run("pacman -Rdd --noconfirm pacman-contrib")
    updates("21-missing")
    check("nothing starts by itself", run(UNIT) == "inactive")
    works(f"{PACMAN} -S pacman-contrib fakeroot binutils debugedit", "what the page asks for")
    offer("next")
    click(*AGAIN)
    time.sleep(10)
    shot("22-ready")
    press("23-nobody-to-ask")
    check("with an older login nobody can be asked, and nothing starts",
          run(UNIT) == "inactive" and not asked())
    only_login()
    click(*EVERYTHING)
    check("the password is asked for", until(asked, 10))
    time.sleep(1)
    shot("24-password")
    vm.keys("esc")
    time.sleep(2)
    shot("25-cancelled")
    check("cancelled: nothing starts", run(UNIT) == "inactive")
    run("touch /var/lib/pacman/db.lck")
    click(*EVERYTHING)
    time.sleep(2)
    shot("26-locked")
    check("another pacman: no password, nothing starts",
          run(UNIT) == "inactive" and not asked())
    run("rm /var/lib/pacman/db.lck; systemctl stop serve-sash")
    click(*EVERYTHING)
    time.sleep(32)
    shot("27-too-slow")
    check("no password in 25 s: nothing starts", run(UNIT) == "inactive")
    vm.type_text(f"{WHO}\n")
    time.sleep(3)
    check("nor when it comes late", run(UNIT) == "inactive")
    # polkit remembers it now: no second question.
    click(*EVERYTHING)
    check("the server gone: the update fails", until(lambda: run(UNIT) == "failed", 60))
    time.sleep(2)
    shot("28-failed")
    updates("29-server-down", 15)
    check("and changes nothing", run("pacman -Q sash-core") == "sash-core 0.2.1-1", "")
    run(repository)

    run("mkdir -p /etc/pacman.d/hooks; printf '[Trigger]\\nOperation = Upgrade\\nType = Package\\n"
        "Target = sash-core\\n[Action]\\nWhen = PreTransaction\\nExec = /usr/bin/sleep 25\\n' "
        "> /etc/pacman.d/hooks/pause.hook")
    updates("30-ready")
    shell = pid("sash-shell")
    press("31-password")
    check("the update runs", until(lambda: run(UNIT) == "activating", 10))
    updates("32-opened-again", 4)
    check("also with Settings closed", run(UNIT) == "activating")
    check("it holds off sleep and shutdown", "Installing updates" in run(
        "systemd-inhibit --list --no-pager"))
    check("it ends well", until(lambda: run(UNIT) == "inactive", 90))
    time.sleep(9)
    shot("33-done")
    check("Sash is the new version", run("pacman -Q sash-core") == "sash-core 0.2.2-1")
    check("the shell started again by itself", pid("sash-shell") not in (None, "", shell))
    run("rm /etc/pacman.d/hooks/pause.hook")

    # pacman's questions, with packages made here.
    run(r"""cat > /tmp/toys <<'END'
set -e
make() {
    mkdir -p /tmp/toy/$1-$2 && cd /tmp/toy/$1-$2
    printf "pkgname=$1\npkgver=$2\npkgrel=1\narch=(any)\n$3\npackage() { install -d \$pkgdir/usr/share/$1; }\n" > PKGBUILD
    PKGDEST=/tmp/$4 makepkg -df > /dev/null 2>&1
}
mkdir -p /tmp/now /tmp/conflict /tmp/replaces /tmp/depends
make toy-a 1 "" now; make toy-b 1 "" now; make toy-c 1 "depends=(toy-a=1)" now
make toy-a 2 "conflicts=(toy-b)" conflict
make toy-n 5 "replaces=(toy-b)\nconflicts=(toy-b)" replaces
make toy-a 2 "" depends
for r in conflict replaces depends; do repo-add -q /tmp/$r/toy.db.tar.gz /tmp/$r/*.pkg.tar.zst; done
END
true""")
    run(f"runuser -u {WHO} -- bash /tmp/toys", 170)
    run(f"{PACMAN} -U /tmp/now/toy-[ab]*; printf '[toy]\\nSigLevel = Never\\n"
        "Server = file:///tmp/toys-now\\n' >> /etc/pacman.conf")
    toys = "pacman -Q | grep ^toy | paste -sd' '"

    def toy(folder, name):
        run(f"rm -rf /tmp/toys-now /home/{WHO}/.cache/sash/updates/fetched; "
            f"cp -r /tmp/{folder} /tmp/toys-now")
        updates(name)

    toy("conflict", "40-conflict")
    press("41-password")
    check("a conflict stops the update", until(lambda: run(UNIT) == "failed", 60))
    time.sleep(2)
    shot("42-conflict-said")
    check("and changes nothing", run(toys) == "toy-a 1-1 toy-b 1-1", run(toys))
    toy("replaces", "43-replaces")
    click(1338, 502)
    time.sleep(1)
    shot("44-replaces-list")
    run(f"{PACMAN} -U /tmp/now/toy-c*")
    toy("depends", "45-no-longer-fits")
    click(*EVERYTHING)
    time.sleep(2)
    check("what no longer fits is not offered", run(UNIT) == "failed"
          and run(toys) == "toy-a 1-1 toy-b 1-1 toy-c 1-1", run(toys))


OLDER = "linux-7.3.10.arch1-1-x86_64.pkg.tar.zst"


def ordinary():
    """A computer with a desktop on it already: polkit runs since the start (its helper's socket
    comes only then), and the person is an administrator."""
    run(f"usermod -aG wheel {WHO}")
    works(f"{PACMAN} -S --needed polkit", "polkit was there before Sash")
    restart()


def new_kernel_waits():
    """An older kernel on the disk, which does not run."""
    works(f"cd /tmp && curl -fsSO https://archive.archlinux.org/packages/l/linux/{OLDER} && "
          f"{PACMAN} -U {OLDER}", "an older kernel")


def older_kernel():
    """The older kernel runs, so that the update replaces the running one."""
    new_kernel_waits()
    restart()
    check("it runs", run("uname -r") == "7.3.10-arch1-1", run("uname -r"))
    start_sash()
    check("the desktop on it", desktop("49-older-kernel"))


def button_ready():
    """Nothing more to install, and nothing that runs by itself."""
    got = run("pacman -Qq pacman-contrib fakeroot | paste -sd' '")
    check("pacman-contrib and fakeroot came along", got == "fakeroot pacman-contrib"
          or got == "pacman-contrib fakeroot", got)
    timers = run("systemctl is-enabled paccache.timer; systemctl is-active paccache.timer")
    check("paccache.timer is off", timers.split() == ["disabled", "inactive"], timers)
    only_login()
    updates("50-ready", 15)


def helper_started():
    """polkit came with Sash, and the script started its helper."""
    run(f"usermod -aG wheel {WHO}")
    state = run(f"{HELPER}; systemctl is-enabled polkit-agent-helper.socket").split()
    check("polkit's helper runs, and was not switched on", state == ["active", "static"], str(state))


def restart_first():
    """polkit came with Sash by hand: no password can be given before a restart, and the page
    says so. After it the button works."""
    run(f"usermod -aG wheel {WHO}")
    click(*EVERYTHING)
    time.sleep(5)
    shot("56-restart-first")
    check("nothing starts", run(UNIT) == "inactive")
    restart()
    check("the helper runs after it", run(HELPER) == "active", run(HELPER))
    start_sash()
    check("the desktop", desktop("57-restarted"))
    button_ready()


def new_kernel():
    """Everything through the button: "Restart to finish"."""
    press("51-pressed")
    check("the update runs", until(lambda: run(UNIT) == "activating", 10))
    time.sleep(3)
    shot("52-running")
    check("it ends well", until(lambda: run(UNIT) == "inactive", 600, 2))
    time.sleep(9)
    shot("53-restart-to-finish")
    new = run("pacman -Q linux")
    check("a new kernel", "7.3.10" not in new, f"{new}; running: {run('uname -r')}")
    restart()
    check("it runs after the restart", "7.3.10" not in run("uname -r"), run("uname -r"))
    start_sash()
    desktop("54-restarted")
    updates("55-nothing-to-finish", 15)


# Each on a computer of its own.
RUNS = {
    "new": (install, browser, first_start, new_look, keyring, remove),
    "gnome": (install, first_start, gnome),
    "update": (install_before, first_start, update, unchanged, login_screen),
    "kept": (install_before, first_start, choices, update_with_choices, kept_after),
    "light": (install, light_login),
    "switch": (switch,),
    "button": (ordinary, install, older_kernel, button_ready, new_kernel),
    "updated": (ordinary, install_before, first_start, update, new_kernel_waits, button_ready,
                new_kernel),
    "bare": (install, helper_started, first_start, new_kernel_waits, button_ready, new_kernel),
    "hand": (by_hand, first_start, new_kernel_waits, button_ready, restart_first, new_kernel),
    "settings": (install_before, first_start, settings_update),
}
# It follows a movement of 233 ms: with nothing beside it, at the end.
ALONE = ("light",)


def every_run():
    """All of RUNS, some at the same time, each as this program with its parts."""
    image()
    waiting, going, codes = [n for n in RUNS if n not in ALONE] + list(ALONE), {}, {}
    while waiting or going:
        while waiting and len(going) < (1 if waiting[0] in ALONE else int(
                os.environ.get("SASH_VM_JOBS", "3"))):
            name = waiting.pop(0)
            folder = os.path.join(OUT, name)
            os.makedirs(folder, exist_ok=True)
            with open(os.path.join(folder, "log.txt"), "w") as log:
                going[name] = subprocess.Popen(
                    [sys.executable, "-I", __file__, HOME, folder,
                     *(part.__name__ for part in RUNS[name])], stdout=log, stderr=log)
        for name in [n for n, p in going.items() if p.poll() is not None]:
            codes[name] = going.pop(name).returncode
            with open(os.path.join(OUT, name, "log.txt")) as log:
                print(f"=== {name}\n{log.read()}", flush=True)
        time.sleep(2)
    print("in all:", *(f"{name} {'ok' if code == 0 else 'FAILED'}" for name, code in codes.items()))
    return any(codes.values())


if not ONLY:
    sys.exit(every_run())
set_up()
try:
    for name in ONLY:
        print(f"== {name}", flush=True)
        globals()[name]()
finally:
    try:
        text = run("journalctl -b -o short --no-pager -p warning | tail -n 300", 60)
        with open(os.path.join(OUT, "journal.txt"), "w") as f:
            f.write(text)
    finally:
        vm.stop()
bad = [name for name, ok in results if not ok]
print(f"{len(results) - len(bad)} passed, {len(bad)} failed")
sys.exit(bool(bad))
