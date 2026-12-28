# SPDX-License-Identifier: Apache-2.0
#
# The real sash-dm in the test guest, as root there, with two made-up people: run it before
# every change to logging in reaches a real computer (docs/sash-dm.md, "Tests"). It uses a
# throwaway overlay on the disk prepare.py made, so the guest is always as after its setup.
# Prints PASS/FAIL per check; screenshots of the guest's own display and its journal go to
# OUTDIR. QEMU runs as you, shows nothing on the host, and is ended at the end.
#
#   tools/vm/login-build.sh ~/.cache/sash/vm new
#   python3 -I tools/vm/login.py ~/.cache/sash/vm/new.iso [OUTDIR [PART...]]

import base64
import os
import re
import struct
import sys
import time
import zlib

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
sys.path.insert(0, os.path.join(ROOT, "tools", "vm"))
import vm as vmlib  # noqa: E402

ISO = os.path.abspath(sys.argv[1])
OUT = sys.argv[2] if len(sys.argv) > 2 else os.path.join(vmlib.CACHE, "login-out")
# Only these parts (functions below), from a login screen started by hand; to look into one.
ONLY = sys.argv[3:]
WORK = os.path.join(vmlib.CACHE, "login")
DISK = os.path.join(vmlib.CACHE, "guest", "guest.qcow2")
# The two halves of alice's picture, and where to look for them (1920 x 1200).
LEFT, RIGHT = (150, 40, 90), (40, 90, 150)
# The accents sash-theme draws in the dark look: hers, and the default (his).
PURPLE, TEAL = (0xA7, 0x8B, 0xFA), (0x5E, 0xC4, 0xBE)
SPOTS = ((300, 600), (1600, 600))
TRY = "sash-dm-try"
SERVICE = "sash-dm"
results = []
vm = None


def check(name, ok, detail=""):
    results.append((name, bool(ok)))
    print(f"{'PASS' if ok else 'FAIL'}  {name}  {detail}", flush=True)
    return ok


def run(command, timeout=60):
    return vm.run(command, timeout)[0]


def until(what, seconds=20, every=0.2):
    """what()'s first true answer, or its last one."""
    end = time.monotonic() + seconds
    while not (got := what()) and time.monotonic() < end:
        time.sleep(every)
    return got


def pixels(path):
    """A PPM from QEMU: (width, height, the bytes)."""
    data = open(path, "rb").read()
    _, width, height, _ = data.split(maxsplit=4)[:4]
    return int(width), int(height), data[-3 * int(width) * int(height):]


def look():
    """The guest's display now: (width, height, bytes)."""
    path = os.path.join(WORK, "now.ppm")
    vm.screendump(path, "ppm")
    return pixels(path)


def at(picture, x, y):
    width, _, data = picture
    return tuple(data[3 * (y * width + x):][:3])


def near(a, b, by=30):
    return all(abs(x - y) <= by for x, y in zip(a, b))


def is_black(picture):
    # Every 997th byte: no picture of Sash's is black there nearly everywhere (QEMU's own,
    # with the display off, has a line of text).
    some = picture[2][::997]
    return sum(b < 8 for b in some) > 0.95 * len(some)


def shows_alices_picture():
    picture = look()
    return all(near(at(picture, *spot), colour, 45)
               for spot, colour in zip(SPOTS, (LEFT, RIGHT)))


def shot(name):
    vm.screendump(os.path.join(OUT, f"{name}.png"))


def front():
    return run("cat /sys/class/tty/tty0/active")


class Journal:
    """What a unit and the sessions said since this was made."""

    def __init__(self, unit):
        self.unit = unit
        self.cursor = run("journalctl -b -n 0 --show-cursor -o cat | sed -n 's/^-- cursor: //p'")

    def text(self):
        return run(f"journalctl -o cat --no-pager --after-cursor='{self.cursor}' "
                   f"_SYSTEMD_UNIT={self.unit}.service + SYSLOG_IDENTIFIER=sash-dm-session "
                   "| grep -aE '^sash-(dm|greeter): |start-up|taking the display'")

    def has(self, words, seconds=20):
        return until(lambda: words in self.text(), seconds)


def start_by_hand():
    """As docs/sash-dm.md, "Trying it by hand"."""
    run(f"systemd-run --unit={TRY} --collect -p KillMode=mixed -p TimeoutStopSec=30 "
        "-p KeyringMode=shared /usr/bin/sash-dm --vt 8")


def greeter_shows(vt):
    """The login screen is on its terminal and has drawn."""
    return until(lambda: front() == f"tty{vt}" and "sash-greeter" in run("ps -eo comm")
                 and not is_black(look()), 25)


def type_password(password):
    # The first key only wakes the screen.
    time.sleep(0.7)
    vm.keys("spc")
    time.sleep(0.7)
    vm.type_text(password + "\n")


def session_of(name):
    """(session, VTNr, State) of the user's sessions on the seat, from logind."""
    ids = run(f"loginctl list-sessions --no-legend | awk '$3 == \"{name}\" && $4 == \"seat0\" "
              "{print $1}'").split()
    got = []
    for one in ids:
        shown = run(f"loginctl show-session {one} -p VTNr -p State")
        got.append((one, int(re.search(r"VTNr=(\d+)", shown)[1]),
                    re.search(r"State=(\w+)", shown)[1]))
    return got


def hears_keys(name):
    """The desktop opens its input devices last, once the login screen's picture is gone."""
    return "input devices open" in run(
        f"journalctl -b -o cat --no-pager _PID=$(pgrep -u {name} -x sash-wm)")


def desktop_on(name, vt, seconds=15):
    """The user's desktop runs on `vt`, in front, drawn and with its keyboard."""
    return until(lambda: front() == f"tty{vt}" and any(
        s[1:] == (vt, "active") for s in session_of(name))
        and "sash-shell" in run(f"ps -o comm -u {name}") and not is_black(look()) and hears_keys(name),
        seconds)


def log_in(name, vt, title, unit=TRY, overlaps=True, watch=False):
    """Logs in at the login screen that shows, and checks which way it went."""
    journal = Journal(unit)
    type_password(f"pw{name}")
    frames = []
    if watch:
        end = time.monotonic() + 4
        while time.monotonic() < end:
            frames.append((time.monotonic(), is_black(look())))
    check(f"{title}: the desktop is on terminal {vt}", desktop_on(name, vt),
          f"front={front()} sessions={session_of(name)}")
    # The journal can be seconds behind the display after a start of the guest.
    if overlaps:
        journal.has("the session comes to the front", 10)
    text = journal.text()
    behind = "the session starts behind the login screen" in text
    if overlaps:
        check(f"{title}: behind the login screen, then to the front", behind
              and "the session comes to the front" in text and "no terminal" not in text)
        check(f"{title}: the display never goes off", "everything off first" not in text
              and "how=Flip" in re.sub(r"\x1b\[[0-9;]*m", "", text))
    else:
        check(f"{title}: after the login screen", not behind and "the session starts" in text)
    if watch:
        gap = max(b[0] - a[0] for a, b in zip(frames, frames[1:]))
        check(f"{title}: no black picture in between", not any(b for _, b in frames),
              f"{len(frames)} pictures in 4 s, at most {gap * 1000:.0f} ms apart, "
              f"{sum(b for _, b in frames)} black")
    return text


def log_out(name, title, vt=8):
    vm.keys("meta_l", "shift", "e")
    shows = greeter_shows(vt)
    left = [s for s in session_of(name) if s[2] != "closing"]
    check(f"{title}: the login screen is back", shows and not left, f"front={front()} {left}")


def in_the_desktop(command):
    """Types a command into a terminal of the desktop (its recovery key)."""
    vm.keys("meta_l", "ret")
    until(lambda: "foot" in run("ps -eo comm"), 10)
    time.sleep(1.5)
    vm.type_text(command + "\n")
    time.sleep(1)


def halves(_):
    return bytes(LEFT) * 640 + bytes(RIGHT) * 640


def ladder(row):
    """Every row of its own colour, none like the desktop's: a row says where it was."""
    return bytes((255, row // 4, 255 - row // 4)) * 1280


def picture(path, name, row=halves):
    raw = b"".join(b"\0" + row(y) for y in range(800))
    chunk = lambda kind, data: (struct.pack(">I", len(data)) + kind + data
                                + struct.pack(">I", zlib.crc32(kind + data)))
    png = (b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 1280, 800, 8, 2, 0, 0, 0))
           + chunk(b"IDAT", zlib.compress(raw, 9)) + chunk(b"IEND", b""))
    put(path, png)
    run(f"chown {name}: {path}")


def put(path, data):
    text = base64.b64encode(data).decode()
    run(f": > {path}.b64")
    for i in range(0, len(text), 2000):
        run(f"echo {text[i:i + 2000]} >> {path}.b64")
    run(f"base64 -d {path}.b64 > {path}; rm {path}.b64")


def set_up():
    global vm
    if not os.path.exists(DISK):
        sys.exit("the guest is not set up; run tools/vm/prepare.py first")
    os.makedirs(WORK, exist_ok=True)
    os.makedirs(OUT, exist_ok=True)
    # Always the disk as it was set up: this overlay is thrown away.
    for name in ("guest.qcow2", "OVMF_VARS.4m.fd"):
        path = os.path.join(WORK, name)
        if os.path.exists(path):
            os.remove(path)
    vm = vmlib.VM(WORK, DISK, ISO)
    vm.start()
    vm.login()
    put("/root/login-guest.sh", open(os.path.join(ROOT, "tools/vm/login-guest.sh"), "rb").read())
    for command in ("setup", "install /mnt/sash"):
        if command.startswith("install"):
            run("mkdir -p /mnt/sash && mount -o ro /dev/sr0 /mnt/sash")
        out, status = vm.run(f"sh /root/login-guest.sh {command}", 600)
        if status != 0:
            sys.exit(f"the guest's {command} failed:\n{out}")
    print("built from:", run("cat /mnt/sash/commit"))
    print("guest:", run("uname -r"), run("systemctl --version | head -n 1"), flush=True)
    picture("/home/alice/picture.png", "alice")
    run("install -d -o alice -g alice -m 700 /home/alice/.local /home/alice/.local/state "
        "/home/alice/.local/state/sash; "
        "printf 'wallpaper=/home/alice/picture.png\\naccent=purple\\n' "
        "> /home/alice/.local/state/sash/settings; "
        "chown alice: /home/alice/.local/state/sash/settings")


def self_check():
    made = run("ls /sys/class/vc | grep -E '^vcs[0-9]'").split()
    out, status = vm.run("SASH_DM_CHECK_TERMINALS=1 /mnt/sash/sash-dm-tests --exact "
                         "vt::tests::real_terminals --ignored --nocapture --test-threads=1")
    open(os.path.join(OUT, "check-terminals.txt"), "w").write(out)
    check("the self-check (tools/check-terminals.sh) passes", status == 0
          and "All steps worked" in out, f"made before: {' '.join(made)}")
    # As after a start of the computer: none of them made.
    run("for n in 7 9 10; do deallocvt $n 2>/dev/null; done")


def by_hand():
    start_by_hand()
    check("the login screen is on terminal 8", greeter_shows(8))
    made = run("ls /sys/class/vc | grep -E '^vcs[0-9]'").split()
    check("terminal 7 was never made (the owner's case)", "vcs7" not in made, " ".join(made))
    shot("01-login-screen")

    journal = Journal(TRY)
    type_password("wrong")
    check("a wrong password is refused", journal.has("a login was refused"))
    time.sleep(1)
    shot("02-wrong-password")

    log_in("alice", 7, "first login", watch=True)
    shot("03-desktop")
    wm = run("pgrep -u alice -x sash-wm")
    env = run(f"tr '\\0' '\\n' < /proc/{wm}/environ")
    check("the desktop's environment", "XDG_VTNR=7" in env and "XDG_SEAT=seat0" in env
          and "SASH_DM_FD" not in env, re.findall(r"XDG_\w+=\S+", env))
    ids = run(f"grep -E '^(Uid|Gid|CapEff|NoNewPrivs)' /proc/{wm}/status | tr -s '\\t\\n' ' '")
    alice = run("id -u alice")
    check("it runs as the user, with no rights left", f"Uid: {alice} {alice} {alice} {alice}" in ids
          and "CapEff: 0000000000000000" in ids, ids)
    check("nothing of the login screen is left", until(
        lambda: run("ps -o comm= -u sash-dm | grep -c '^sash'") == "0", 5))

    # The consoles.
    vm.keys("ctrl", "alt", "f3")
    check("Ctrl+Alt+F3", until(lambda: front() == "tty3", 5))
    vm.keys("ctrl", "alt", "f7")
    check("Ctrl+Alt+F7, back in the desktop",
          until(lambda: front() == "tty7" and not is_black(look()), 5))
    # The desktop opens the keyboard again only now.
    time.sleep(2)
    vm.keys("ctrl", "alt", "f8")
    note = until(lambda: front() == "tty8" and run("setterm --dump 8 --file /dev/stdout"), 5)
    check("Ctrl+Alt+F8 says where the desktop is", "F7" in str(note), " ".join(str(note).split()))
    shot("04-terminal-8")
    vm.keys("ctrl", "alt", "f7")
    until(lambda: front() == "tty7", 5)
    time.sleep(2)

    log_out("alice", "logging out")
    time.sleep(1)
    check("the login screen shows the user's shared picture", shows_alices_picture(),
          str([at(look(), *s) for s in SPOTS]))
    shot("05-shared-picture")
    log_in("alice", 7, "second login")
    log_out("alice", "logging out again")

    # A program that goes on after logging out keeps its session and its terminal. (With
    # "Keep the desktop smooth" it is not in the session, and ends with the user manager.)
    keep_smooth("alice", "off")
    log_in("alice", 7, "third login")
    in_the_desktop("setsid -f sleep 1000")
    check("a program is left running", run("pgrep -u alice -x sleep"))
    log_out("alice", "logging out with a program left")
    check("its session is closing", any(s[1:] == (7, "closing") for s in session_of("alice")),
          session_of("alice"))
    log_in("alice", 9, "the login after it")
    log_out("alice", "logging out of 9")
    run("kill $(pgrep -u alice -x sleep)")
    until(lambda: not session_of("alice"), 10)
    log_in("alice", 7, "once it has ended")
    log_out("alice", "logging out of 7 again")
    keep_smooth("alice", "on")


def keep_smooth(name, value):
    """The switch as the user left it, while nobody of that name is logged in."""
    path = f"/home/{name}/.local/state/sash/settings"
    run(f"sed -i '/^session.keep_smooth=/d' {path}; echo session.keep_smooth={value} >> {path}")


def the_reserve():
    """What a login starts for "Keep the desktop smooth" with the guest's real systemd, what
    the login screen never has, and that nothing is left after logging out."""
    uid = run("id -u alice")
    group = (f"/sys/fs/cgroup/user.slice/user-{uid}.slice/user@{uid}.service/sashapps.slice")
    holders = "pgrep -c -f '^/proc/self/exe --hold-reserve'"
    limit = lambda: run(f"cat {group}/memory.high 2>/dev/null")
    where = lambda name: run(f"cat /proc/$(pgrep -n -u alice -x {name})/cgroup")
    until(lambda: not session_of("alice"), 10)
    run("install -d -o alice -g alice /home/alice/.config /home/alice/.config/autostart; "
        "printf '[Desktop Entry]\\nType=Application\\nName=One\\nExec=sleep 2000\\n' "
        "> /home/alice/.config/autostart/one.desktop")
    # The user manager of an earlier login, and its groups, last 10 s longer than that.
    groups = lambda: run("find /sys/fs/cgroup -name 'sash-app-*' -o -name sashapps.slice")
    before = groups()
    ended = until(lambda: run(f"systemctl is-active user@{uid}") != "active", 30, 1)
    check("the login screen keeps no memory", ended and run(holders) == "0" and not groups(),
          f"left by the login before: {before or 'nothing'}; now: {groups() or 'nothing'}")
    log_in("alice", 7, "with the reserve")
    until(lambda: limit().isdigit(), 15)
    total = int(run("awk '/^MemTotal/ {print $2}' /proc/meminfo")) * 1024
    check("the apps' limit is the memory less a tenth", limit().isdigit()
          and abs(int(limit()) - total * 0.9) < total * 0.01, f"{limit()} of {total}")
    check("one holder", run(holders) == "1", run(holders))
    check("a startup app is in a group of its own", until(
        lambda: "/sashapps.slice/sash-app-" in where("sleep"), 10), where("sleep"))
    in_the_desktop("true")
    check("so is a terminal that sash-wm started", "/sashapps.slice/sash-app-" in where("foot"),
          where("foot"))
    check("Sash itself is in the session", all(
        re.search(r"/session-\w+\.scope$", where(name)) for name in ("sash-wm", "sash-shell")),
          f"{where('sash-wm')} {where('sash-shell')}")
    session = session_of("alice")[0][0]
    kept = run(f"systemctl show session-{session}.scope -p MemoryMin -p MemoryLow")
    check("the session's own memory is kept", "MemoryMin=268435456" in kept
          and "MemoryLow=536870912" in kept, kept.replace("\n", " "))
    said = run("journalctl -b -o cat --no-pager SYSLOG_IDENTIFIER=sash-dm-session "
               "| grep -aE 'apps may use|no memory is kept|group of their own'")
    print("      ", said)
    log_out("alice", "logging out with the reserve")
    check("the holder is gone, and the limit with it", until(
        lambda: run(holders) == "0" and limit() in ("", "max"), 5), limit())
    check("the startup app ends with the user manager", until(
        lambda: not run("pgrep -u alice -x sleep"), 30, 1))
    check("no group is left", until(lambda: not run(f"ls -d {group} 2>/dev/null"), 10))
    keep_smooth("alice", "off")
    log_in("alice", 7, "with the switch off")
    time.sleep(3)
    check("switched off: no holder, no limit, apps beside Sash", run(holders) == "0"
          and limit() in ("", "max") and "/session-" in where("sleep"), where("sleep"))
    run("kill $(pgrep -u alice -x sleep)")
    run("rm /home/alice/.config/autostart/one.desktop")
    log_out("alice", "logging out with the switch off")
    keep_smooth("alice", "on")


def the_slide():
    """After the password the login screen stays as it is, fades to its clock right before
    the desktop comes, and that leaves by the top with the desktop under it. Seen from outside, in the pictures of the guest's display;
    the picture the user shared is not their wallpaper this once, to tell them apart."""
    log_in("alice", 7, "before the slide")
    time.sleep(2)
    picture(f"/var/lib/sash/greeter/{run('id -u alice')}/background.png", "alice", ladder)
    log_out("alice", "logging out before the slide")
    time.sleep(1.5)
    check("the slide: the login screen has the other picture", at(look(), 30, 600)[0] > 240,
          at(look(), 30, 600))
    # Not over the turn of a minute: the clock is in the picture.
    until(lambda: int(run("date +%S").lstrip("0") or 0) < 40, 30, 1)
    journal = Journal(TRY)
    type_password("pwalice")
    frames = []
    end = time.monotonic() + 5
    while time.monotonic() < end:
        path = os.path.join(WORK, "slide.ppm")
        vm.screendump(path, "ppm")
        width, height, data = pixels(path)
        line = 3 * width
        # How much of the left edge is the picture's: all, then less, then nothing (14 px
        # in: between the pointer, in the corner, and the login screen's pills).
        rows = 0
        while rows < height and data[rows * line + 42] > 240:
            rows += 1
        frames.append((time.monotonic(), rows, data))
        if rows == 0 and sum(1 for f in frames if f[1] == 0) > 25:
            break
    desktop_on("alice", 7)
    time.sleep(1)
    width, height, last = look()
    line = 3 * width
    whole = [f for f in frames if f[1] == height]
    moving = [f for f in frames if 0 < f[1] < height]
    heights = [f[1] for f in frames]
    print("      rows of it, picture by picture:", re.sub(r"(\b\d+\b)( \1\b)+", r"\1 ..",
                                                        " ".join(map(str, heights))))
    # Every picture from the last whole one on, to look at.
    later = frames[len(frames) - next((i for i, f in enumerate(reversed(frames))
                                       if f[1] == height), 0) - 1:]
    for i, frame in enumerate(later[:8]):
        open(os.path.join(OUT, f"slide-{i}.ppm"), "wb").write(
            b"P6\n%d %d\n255\n" % (width, height) + frame[2])
    # And every one that has no place in it.
    odd = [f for a, f in zip(frames, frames[1:]) if f[1] > a[1]]
    odd += [a for a, f in zip(frames, frames[1:]) if f[1] > a[1]]
    for i, frame in enumerate(odd[:8]):
        open(os.path.join(OUT, f"odd-{i}.ppm"), "wb").write(
            b"P6\n%d %d\n255\n" % (width, height) + frame[2])
    check("the slide: it is seen on its way", moving, f"{len(moving)} pictures")
    check("the slide: it only rises, and is gone", heights == sorted(heights, reverse=True)
          and heights[-1] == 0)
    check("the slide: no black picture", not any(is_black((0, 0, f[2])) for f in frames),
          f"{len(frames)} pictures")
    if not whole or not moving:
        return
    stood = whole[-1][2]
    # Before it: the login screen as it was while the password was checked, longest of all
    # its pictures, then the fade, then the clock alone.
    counts = {}
    for f in whole:
        counts[f[2]] = counts.get(f[2], 0) + 1
    checking = max((p for p in counts if p != stood), key=counts.get)
    kept = [i for i, f in enumerate(whole) if f[2] == checking]
    bare = next(i for i, f in enumerate(whole) if f[2] == stood)
    ms = lambda a, b: f"{(b - a) * 1000:.0f} ms"  # noqa: E731
    print("      as it was", ms(whole[kept[0]][0], whole[kept[-1]][0]), "/ fading",
          ms(whole[kept[-1]][0], whole[bare][0]), "/ the clock alone",
          ms(whole[bare][0], moving[0][0]))
    check("the slide: the login screen stays as it was until the fade", len(kept) >= 3
          and kept == list(range(kept[0], kept[-1] + 1)) and kept[-1] < bare,
          f"{len(kept)} equal pictures")
    check("the slide: then the clock alone, to the pixel, and not for long",
          all(f[2] == stood for f in whole[bare:]) and moving[0][0] - whole[bare][0] < 0.6,
          f"{len(whole) - bare} equal pictures")
    for i, frame in enumerate(whole[max(0, kept[-1]):bare + 1][:9]):
        open(os.path.join(OUT, f"fade-{i}.ppm"), "wb").write(
            b"P6\n%d %d\n255\n" % (width, height) + frame[2])
    shot_path = os.path.join(OUT, "slide-stands.ppm")
    open(shot_path, "wb").write(b"P6\n%d %d\n255\n" % (width, height) + stood)

    def differ(a, b, first_row):
        """Pixels that differ, but for the desktop's pointer in the corner (24 x 24)."""
        return sum(a[i:i + 3] != b[i:i + 3] and not (
            first_row + i // line < 24 and i % line < 72) for i in range(0, len(a), 3))
    # What rises is what stood, the clock in it: the session drew the login screen's picture.
    off = [differ(f[2][:f[1] * line], stood[(height - f[1]) * line:], 0) for f in moving]
    check("the slide: what rises is the login screen's picture, to the pixel", not any(off),
          f"pixels that differ: {off}")
    # Under it the finished desktop: the dock is there from the first row that shows.
    off = [differ(f[2][f[1] * line:], last[f[1] * line:], f[1]) * 3
           / max(1, len(last) - f[1] * line) for f in moving]
    check("the slide: the desktop under it is finished", max(off) < 0.01,
          "at most %.2f%% of it still changed" % (100 * max(off)))
    print("     ", re.findall(r"start-up.*", journal.text())[-12:],
          run("journalctl -b -o short-precise --no-pager | grep -aE 'fades to its clock|has "
              "faded|picture (shows|rises|is gone)|behind the login' | tail -6"))
    log_out("alice", "logging out after the slide")


def the_plain_way():
    """Any other desktop starts after the login screen: here Sash's, by another command."""
    entry = "/usr/share/wayland-sessions/sash.desktop"
    run(f"sed -i 's|^Exec=|Exec=/usr/bin/env |' {entry}")
    log_in("alice", 7, "the plain way", overlaps=False)
    log_out("alice", "logging out of it")
    run(f"sed -i 's|^Exec=/usr/bin/env |Exec=|' {entry}")


def none_free():
    """Every terminal is in use: no session, the screen says so, the journal says why."""
    put("/root/hold.py", b"""import os, time
held = [os.open(f'/dev/tty{n}', os.O_RDWR | os.O_NOCTTY) for n in range(7, 63) if n != 8]
time.sleep(1000)
""")
    run("systemd-run --unit=hold --collect python3 -I /root/hold.py")
    time.sleep(1)
    journal = Journal(TRY)
    type_password("pwalice")
    check("no terminal is free: the journal counts them",
          journal.has("looking for a terminal: 55 in use, 0 failed"))
    check("the login screen comes back", greeter_shows(8) and not session_of("alice"))
    time.sleep(1)
    shot("11-no-terminal")
    run("systemctl stop hold")
    log_in("alice", 7, "once they are free")
    log_out("alice", "logging out after that")


def click(x, y):
    vm.pointer_abs(x, y, 1920, 1200)
    vm.button("left", True)
    vm.button("left", False)


def another_person():
    journal = Journal(TRY)
    time.sleep(0.7)
    vm.keys("spc")
    time.sleep(0.7)
    # The pill with the name, then the other one beside it.
    click(140, 1161)
    time.sleep(0.7)
    shot("06-people")
    click(193, 1161)
    time.sleep(1.5)
    shot("07-the-other-one")
    check("who shared nothing: the stand-in, and the log says why",
          journal.has("the picture is the stand-in: the user shares nothing", 5)
          and not shows_alices_picture())
    vm.type_text("pwbob\n")
    check("the other person's desktop is on terminal 7", desktop_on("bob", 7),
          f"front={front()} sessions={session_of('bob')}")
    shot("08-the-others-desktop")
    log_out("bob", "the other person logs out")


def the_accent():
    """The login screen has the chosen person's accent, the lock screen the user's own."""
    def drawn(colour, picture):
        data = picture[2]
        return sum(near(data[i:i + 3], colour, 2) for i in range(0, len(data), 3))

    def screen(title, colour, other):
        now = until(lambda: (p := look()) and drawn(colour, p) > 100 and p, 5) or look()
        shot(f"accent-{title.replace(' ', '-')}")
        check(f"the accent: {title}", drawn(colour, now) > 100 and drawn(other, now) == 0,
              f"{drawn(colour, now)} pixels in it, {drawn(other, now)} in the other")

    log_in("alice", 7, "with an accent of her own")
    # What she shares is written a moment after the settings came.
    time.sleep(3)
    vm.keys("meta_l", "l")
    time.sleep(2)
    vm.keys("spc")
    screen("the lock screen", PURPLE, TEAL)
    vm.type_text("pwalice\n")
    time.sleep(2)
    log_out("alice", "logging out with an accent")
    time.sleep(1.5)
    vm.keys("spc")
    screen("her login screen", PURPLE, TEAL)
    click(140, 1161)
    time.sleep(0.7)
    shot("accent-people")
    click(193, 1161)
    screen("the other person", TEAL, PURPLE)
    # Her again, the first in the row: the next part types her password.
    click(140, 1161)
    time.sleep(0.7)
    click(129, 1161)
    screen("her again", PURPLE, TEAL)
    # To the clock again, as the next part finds it.
    vm.keys("esc")


def quick_switch():
    """Another console right after the password: the person stays there."""
    type_password("pwbob")
    vm.keys("ctrl", "alt", "f3")
    time.sleep(8)
    check("another console right after the password: one stays there", front() == "tty3", front())
    sessions = session_of("bob")
    vm.keys("ctrl", "alt", f"f{sessions[0][1] if sessions else 8}")
    check("and the desktop is on its own terminal", desktop_on("bob", 7), session_of("bob"))


def stopping():
    began = time.monotonic()
    run(f"systemctl stop {TRY}", 60)
    took = time.monotonic() - began
    left = run("ps -eo user:12,comm | grep -E ' sash-' ")
    check("SIGTERM during a session: all of it ends", not left and took < 30,
          f"{took:.1f} s {left}")
    # KDGETMODE (0 is text), KDGKBMODE (1 or 3 are a text console's), the owner.
    put("/root/modes.py", b"""import fcntl, os, struct
for n in (7, 8):
    f = os.open(f'/dev/tty{n}', os.O_RDWR | os.O_NOCTTY)
    print(n, struct.unpack('i', fcntl.ioctl(f, 0x4B3B, bytes(4)))[0],
          struct.unpack('i', fcntl.ioctl(f, 0x4B44, bytes(4)))[0], os.fstat(f).st_uid)
""")
    modes = run("python3 -I /root/modes.py")
    check("terminals 7 and 8 are text consoles of root's", re.search(r"7 0 [13] 0", modes)
          and re.search(r"8 0 [13] 0", modes), modes.replace("\n", "; "))
    check("the terminal in front is a text one", front() in ("tty7", "tty8"), front())


def safety_timer():
    start_by_hand()
    greeter_shows(8)
    run("systemd-run --on-active=15s --timer-property=AccuracySec=1s "
        f"--unit={TRY}-stop /bin/sh -c 'systemctl stop {TRY}; chvt 3'")
    type_password("pwbob")
    check("the safety timer: a desktop runs", desktop_on("bob", 7, 12))
    check("the safety timer ends it, terminal 3 comes to the front",
          until(lambda: front() == "tty3" and "sash-" not in run("ps -eo comm"), 40), front())


def killed():
    """sash-dm dies without a word: what it started goes too."""
    start_by_hand()
    greeter_shows(8)
    type_password("pwbob")
    desktop_on("bob", 7)
    run(f"systemctl kill --kill-whom=main -s KILL {TRY}")
    check("sash-dm killed: its session ends", until(
        lambda: "sash-" not in run("ps -eo comm"), 15), run("ps -eo comm | grep sash-"))


def as_the_service():
    """Enabled, from a start of the computer."""
    run("systemctl enable sash-dm.service; systemctl set-default graphical.target; sync")
    vm.write("reboot\n")
    vm.read_until(r"login: ", timeout=300)
    vm.login()
    run("mkdir -p /mnt/sash; mount -o ro /dev/sr0 /mnt/sash")
    check("after a start: the login screen is on terminal 1", greeter_shows(1), front())
    check("the service runs, no text login beside it",
          run("systemctl is-active sash-dm") == "active"
          and run("systemctl is-active getty@tty1") != "active")
    made = run("ls /sys/class/vc | grep -E '^vcs[0-9]'").split()
    shot("09-service")
    # Bob logged in last: his is the screen.
    log_in("bob", 7, "the first login after a start", unit=SERVICE, watch=True)
    print("      made before it:", " ".join(made))
    log_out("bob", "logging out", 1)
    log_in("bob", 7, "the second one", unit=SERVICE)
    log_out("bob", "logging out", 1)
    # A login screen that cannot start: it gives up, and a text login comes.
    run("mv /usr/bin/sash-greeter /usr/bin/sash-greeter.away; "
        "kill $(pgrep -u sash-dm -x sash-greeter)")
    check("a login screen that keeps failing: a text login on terminal 1",
          until(lambda: run("systemctl is-active getty@tty1") == "active", 240, 2)
          and run("systemctl is-active sash-dm") == "failed")
    time.sleep(1)
    shot("10-text-login")
    run("mv /usr/bin/sash-greeter.away /usr/bin/sash-greeter; systemctl reset-failed sash-dm; "
        "systemctl start sash-dm")
    check("started again by hand", greeter_shows(1))
    run("systemctl stop sash-dm")


def journals(name):
    # Over the serial line, a whole run's takes minutes.
    text = run("journalctl --no-pager -o short-precise", 600)
    open(os.path.join(OUT, name), "w").write(text)
    check(f"no password in the journal ({name})", "pwalice" not in text and "pwbob" not in text)
    own = [line for line in text.splitlines()
           if re.search(r"\]: sash-(dm|greeter): ", line)]
    check(f"sash-dm and the login screen name nobody and nothing ({name})", own and not any(
        re.search(r"alice|bob|picture\.png|/home|/var/lib/sash|sash\.desktop", line.split("]: ", 1)[1])
        for line in own), f"{len(own)} lines")


def main():
    try:
        set_up()
        if ONLY:
            start_by_hand()
            greeter_shows(8)
            for part in ONLY:
                globals()[part]()
            journals("journal-by-hand.txt")
            return
        for part in (self_check, by_hand, the_reserve, the_slide, the_accent, the_plain_way,
                     none_free, another_person, quick_switch, stopping, safety_timer, killed):
            print(f"== {part.__name__}", flush=True)
            part()
        journals("journal-by-hand.txt")
        print("== as_the_service", flush=True)
        as_the_service()
        journals("journal-service.txt")
    finally:
        if vm and vm.process:
            vm.stop()
    failed = [name for name, ok in results if not ok]
    print(f"{len(results) - len(failed)} passed, {len(failed)} failed")
    for name in failed:
        print("  failed:", name)
    sys.exit(1 if failed else 0)


main()
