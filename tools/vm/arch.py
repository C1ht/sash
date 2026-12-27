# SPDX-License-Identifier: Apache-2.0
#
# Sash's Arch packages on a computer as a new user has it: Arch's own basic image in QEMU,
# with the oldest x86-64 processor there is. Follows docs/try-sash.md word for word, with a
# repository in a folder signed by a key made in the guest: installs, logs in on a text console,
# start-sash, updates to a second version
# while Sash runs, logs in through sash-dm, removes everything; then a computer where
# tools/install-sash.sh installed Sash goes over to the packages and back.
# Prints PASS/FAIL per check; pictures of the guest's own display go to OUTDIR. Nothing is
# shown on the host. The guest's disk is thrown away at the next run.
#
#   tools/vm/arch-iso.sh PACKAGES ~/.cache/sash/arch-packages/guest
#   python3 -I tools/vm/arch.py ~/.cache/sash/arch-packages/guest [OUTDIR [PART...]]
#
# The image (508 MB, once) is downloaded from Arch and checked. Pictures are of made-up
# content only.

import os
import re
import sys
import time
import urllib.request
import hashlib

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
WORK = os.path.join(HOME, "work")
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
    this share of the area (fractions of the display) is nearly white, as its words are."""
    w, h, pixels = picture()
    r, g, b = pixels[-3 * (4 * w + 5):][:3]
    if not (g > r + 8 and b > r + 8):
        return False
    points = [3 * (y * w + x) for y in range(int(top * h), int(bottom * h))
              for x in range(int(left * w), int(right * w))]
    return sum(min(pixels[i:i + 3]) > 180 for i in points) > share * len(points)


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
    text = text.replace("ADDRESS", PACKAGES).replace(GITHUB, SCRIPTS)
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


def desktop(name):
    ok = until(lambda: pid("sash-wm") and pid("sash-shell") and dock_drawn(), 45)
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
                  credentials=("getty.ttys.serial=ttyS0",))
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


def install():
    offer("first")
    serve()
    enabled = "find /etc/systemd -type l | sort"
    before = run(enabled)
    page(1)
    if run("pacman -Qq sash-desktop 2> /dev/null") != "sash-desktop":
        sys.exit("Sash is not installed: nothing more to try")
    print("     ", run("grep ^Total /tmp/out | tr -s ' ' | paste -sd' '"))
    got = run("pacman -Qq | grep -E '^(sash|oo7|keepassxc|kwallet|gnome-keyring|pipewire-pulse)' "
              "| paste -sd' '").split()
    check("all but the login screen, one keyring, PulseAudio's sound",
          len(got) == 12 and "sash-keyring" in got and "sash-dm" not in got and "oo7" in got
          and "pipewire-pulse" in got, " ".join(got))
    new = set(run(enabled).split()) - set(before.split())
    check("nothing of Sash's was switched on", not any("sash" in n for n in new),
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


def log_in_anew(name):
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
    desktop(name)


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


def update():
    """While Sash runs, as pacman -Syu in its Terminal would."""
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
          and dock_drawn())
    check("logging out", log_out())
    start_sash()
    check("start-sash again, now the new version", desktop("06-next-login")
          and running("sash-wm") == run("sha256sum < /usr/bin/sash-wm"))
    check("logging out again", log_out())


def login_screen():
    """The optional package, started by hand as in docs/sash-dm.md; nothing is switched on."""
    works(f"{PACMAN} -S sash-dm", "pacman -S sash-dm")
    check("installing the login screen does not switch it on",
          run("systemctl is-enabled sash-dm") == "disabled")
    # A new person's keyring, not the one made before with another password.
    run(f"systemctl stop user@$(id -u {WHO}); rm -rf /home/{WHO}/.local/share/keyrings", 60)
    run("systemd-run --unit=sash-dm-try --collect -p KillMode=mixed -p TimeoutStopSec=30 "
        "-p KeyringMode=shared /usr/bin/sash-dm --vt 8")
    check("the login screen shows", until(
        lambda: "sash-greeter" in run("ps -eo comm") and clock_drawn(), 30))
    time.sleep(2)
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


set_up()
try:
    for part in (install, first_start, keyring, gnome, update, login_screen, remove, switch):
        if not ONLY or part.__name__ in ONLY:
            print(f"== {part.__name__}", flush=True)
            part()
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
