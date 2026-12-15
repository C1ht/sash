#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# M9 stage C: one run of sash-wm on the real display, started by the owner from a text
# console (never by Claude). See docs/m9-stage-c.md for the runs and what to check.
#
# - Prints the escape instructions first and waits for Enter.
# - Runs the debug build with --exit-after SECONDS, inside `timeout` (SIGTERM 5 s after
#   that, SIGKILL 5 s after the SIGTERM). SECONDS 0 (owner, 2026-12-15): no watchdog,
#   sash-wm runs until it is quit (Super+Shift+E) or killed by its PID.
# - Writes everything sash-wm logs to ${XDG_CACHE_HOME:-~/.cache}/sash/stage-c/
#   <timestamp>-<name>.log, fsynced line by line, so a hang or a power cycle keeps it.
# - Records sash-wm's PID for the escape steps.
# - Points SASH_DEBUG_PROGRAM_DIR at target/debug unless it is set, so the debug sash-wm
#   starts the dock (sash-shell), Settings and Files from this build.
# - Optionally passes `--mode WxH@R` on (a fixed mode instead of the selection rule).
# - Optionally starts one client once sash-wm is listening (everything after `--`), with
#   a throwaway XDG_CONFIG_HOME; its output goes to the same log.
# - Optionally, with --portal, makes the desktop portal Sash's for the run: checks that
#   sash-shell/data's two files are installed, sets XDG_CURRENT_DESKTOP=Sash in the user
#   bus's activation environment and restarts xdg-desktop-portal (so apps get light or
#   dark from the dock); afterwards puts the previous value back and restarts it again.
# - Or, with --firefox, Firefox on about:blank through start_firefox
#   (tools/measure/common.sh: a throwaway profile, no network, the crash reporter and
#   telemetry off); it is stopped by its recorded PID and its profile removed.
#
# Usage: tools/stage-c.sh SECONDS NAME [--mode WxH@R] [--portal] [--firefox | -- CLIENT ARGS...]
#   e.g. tools/stage-c.sh 20 run1 --mode 5120x1440@60
#        tools/stage-c.sh 0 daily        (no watchdog: runs until Super+Shift+E)
#        tools/stage-c.sh 120 run3 -- kitty --config NONE
#        tools/stage-c.sh 120 run6 --firefox
#        tools/stage-c.sh 300 run7 --portal
# Needs no sudo.
set -u

ROOT=$(cd "$(dirname "$0")/.." && pwd)
# STAGE_C_BIN: another binary (the VM test of this script uses it).
BIN="${STAGE_C_BIN:-$ROOT/target/debug/sash-wm}"
SECONDS_ARG=${1:-}
NAME=${2:-}
shift 2 2>/dev/null || true
MODE=()
if [ "${1:-}" = "--mode" ]; then
    case "${2:-}" in
        [0-9]*x[0-9]*@[0-9]*) MODE=(--mode "$2") ;;
        *) echo "stage-c: --mode takes WxH@R, e.g. 5120x1440@60" >&2; exit 2 ;;
    esac
    shift 2
fi
PORTAL=""
if [ "${1:-}" = "--portal" ]; then
    PORTAL=yes
    shift
fi
FIREFOX=""
if [ "${1:-}" = "--firefox" ]; then
    FIREFOX=yes
    shift
fi
CLIENT=()
if [ "${1:-}" = "--" ]; then
    [ -n "$FIREFOX" ] && { echo "stage-c: --firefox or -- CLIENT, not both" >&2; exit 2; }
    shift
    CLIENT=("$@")
fi

fail() {
    echo "stage-c: $*" >&2
    exit 2
}
case "$SECONDS_ARG" in
    '' | *[!0-9]*) fail "usage: tools/stage-c.sh SECONDS NAME [--mode WxH@R] [--portal] [--firefox | -- CLIENT ARGS...]" ;;
esac
[ "$SECONDS_ARG" -eq 0 ] || { [ "$SECONDS_ARG" -ge 5 ] && [ "$SECONDS_ARG" -le 600 ]; } ||
    fail "SECONDS must be 0 (no watchdog) or 5..600"
case "$NAME" in
    '' | *[!A-Za-z0-9_-]*) fail "NAME: letters, digits, - and _ only (e.g. run1)" ;;
esac
[ -z "${WAYLAND_DISPLAY:-}" ] && [ -z "${DISPLAY:-}" ] ||
    fail "WAYLAND_DISPLAY or DISPLAY is set: run this on a text console (Ctrl+Alt+F3), not inside Hyprland"
case "$(tty)" in
    /dev/tty[0-9]*) ;;
    *) fail "not on a text console ($(tty)); log in on one with Ctrl+Alt+F3" ;;
esac
[ -x "$BIN" ] || fail "$BIN is missing; build it first (in Hyprland): cargo build -p sash-wm"
command -v python3 > /dev/null || fail "python3 is needed for the fsynced log"
PORTAL_DIR=/usr/share/xdg-desktop-portal
if [ -n "$PORTAL" ]; then
    for f in "$PORTAL_DIR/portals/sash.portal" "$PORTAL_DIR/sash-portals.conf"; do
        [ -f "$f" ] || fail "--portal: $f is missing; install both with:
  sudo install -m 644 '$ROOT/sash-shell/data/sash.portal' $PORTAL_DIR/portals/
  sudo install -m 644 '$ROOT/sash-shell/data/sash-portals.conf' $PORTAL_DIR/"
    done
    # The value to put back afterwards (empty: it was not set).
    PREVIOUS_DESKTOP=$(systemctl --user show-environment 2> /dev/null |
        sed -n 's/^XDG_CURRENT_DESKTOP=//p')
fi

DIR="${XDG_CACHE_HOME:-$HOME/.cache}/sash/stage-c"
mkdir -p "$DIR" || fail "cannot create $DIR"
LOG="$DIR/$(date +%Y%m%d-%H%M%S)-$NAME.log"
PIDFILE="$DIR/sash-wm.pid"
FIFO="$DIR/.log-fifo-$$"
TTY=$(tty)

if [ "$SECONDS_ARG" -eq 0 ]; then
    LENGTH="no watchdog"
    QUITS="There is NO watchdog: it runs until you quit it with Super+Shift+E."
    WAIT_STEP="  1. (No watchdog to wait for.)"
else
    LENGTH="$SECONDS_ARG seconds"
    QUITS="It quits by itself after $SECONDS_ARG s; if it does not,
SIGTERM follows 5 s later and SIGKILL 5 s after that."
    WAIT_STEP="  1. Wait $((SECONDS_ARG + 10)) seconds (the two watchdogs)."
fi
cat << EOF

=== sash-wm stage C: $NAME, $LENGTH, mode: ${MODE[1]:-the selection rule} ===

The screen will belong to sash-wm. $QUITS
If the screen stays black or frozen, in this order, waiting a few seconds between the
steps:

$WAIT_STEP
  2. Super+Shift+E (quit), or Ctrl+Alt+F1 (Hyprland) / Ctrl+Alt+F3.
  3. Ctrl+Alt+F4, log in, then:   kill \$(cat $PIDFILE)
     still there after 5 s:       kill -9 \$(cat $PIDFILE)
     When sash-wm is gone, logind gives the display back: Ctrl+Alt+F3 or F1.
  4. Only if SysRq was widened (docs/m9-stage-c.md): Alt+SysRq+R, then Ctrl+Alt+F1.
  5. Last resort: a short press of the power button.

Log (fsynced): $LOG
EOF
if [ ${#CLIENT[@]} -gt 0 ]; then
    echo "Client once sash-wm listens: ${CLIENT[*]}"
fi
if [ -n "$FIREFOX" ]; then
    echo "Firefox once sash-wm listens: about:blank, throwaway profile, no network,"
    echo "crash reporter and telemetry off (start_firefox)"
fi
if [ -n "$PORTAL" ]; then
    echo "Desktop portal: Sash's for the run (XDG_CURRENT_DESKTOP=Sash, the portal"
    echo "restarted), then ${PREVIOUS_DESKTOP:-unset} again"
fi
echo
read -r -p "Press Enter to start (Ctrl+C cancels) " _

# The log writer: every line written and fsynced at once.
mkfifo -m 600 "$FIFO" || fail "cannot create $FIFO"
python3 -I -c '
import os, sys
out = open(sys.argv[1], "ab", buffering=0)
fd = out.fileno()
with open(sys.argv[2], "rb", buffering=0) as fifo:
    for line in fifo:
        out.write(line)
        os.fsync(fd)
' "$LOG" "$FIFO" &
WRITER=$!
exec 3> "$FIFO"
rm -f "$FIFO"
{
    echo "== stage C $NAME: $(date -Is), $LENGTH, $TTY"
    echo "== $(uname -r); sash $(git -C "$ROOT" describe --always --dirty 2> /dev/null)"
    CLIENT_NAME=${CLIENT[*]:-none}
    [ -n "$FIREFOX" ] && CLIENT_NAME="firefox (start_firefox, about:blank)"
    echo "== client: $CLIENT_NAME; mode: ${MODE[1]:-the selection rule}"
} >&3

set_portal_desktop() {
    if [ -n "$1" ]; then
        dbus-update-activation-environment --systemd "XDG_CURRENT_DESKTOP=$1"
    else
        systemctl --user unset-environment XDG_CURRENT_DESKTOP
    fi
    systemctl --user restart xdg-desktop-portal.service
    echo "== portal: XDG_CURRENT_DESKTOP=${1:-unset}, xdg-desktop-portal restarted ($?)" >&3
}
[ -n "$PORTAL" ] && set_portal_desktop Sash

# The debug build starts sash-shell, Settings and Files from here (programs.rs).
export SASH_DEBUG_PROGRAM_DIR="${SASH_DEBUG_PROGRAM_DIR:-$ROOT/target/debug}"
echo "== programs from $SASH_DEBUG_PROGRAM_DIR" >&3

SASH_PID=""
if [ "$SECONDS_ARG" -eq 0 ]; then
    # No watchdog: sash-wm itself is the process waited for.
    RUST_LOG=${RUST_LOG:-sash_wm=debug} "$BIN" --backend drm "${MODE[@]}" >&3 2>&3 &
    TIMEOUT_PID=$!
    SASH_PID=$TIMEOUT_PID
else
    RUST_LOG=${RUST_LOG:-sash_wm=debug} timeout -k 5 -s TERM $((SECONDS_ARG + 5)) \
        "$BIN" --backend drm --exit-after "$SECONDS_ARG" "${MODE[@]}" >&3 2>&3 &
    TIMEOUT_PID=$!
    # sash-wm is the child of timeout: its PID is the one to signal.
    for _ in $(seq 50); do
        SASH_PID=$(ps -o pid= --ppid "$TIMEOUT_PID" | tr -d ' ')
        [ -n "$SASH_PID" ] && break
        sleep 0.1
    done
fi
echo "${SASH_PID:-$TIMEOUT_PID}" > "$PIDFILE"
echo "== sash-wm pid ${SASH_PID:-unknown}, timeout pid $TIMEOUT_PID" >&3

CLIENT_PID=""
if [ ${#CLIENT[@]} -gt 0 ] || [ -n "$FIREFOX" ]; then
    SOCKET=""
    for _ in $(seq 100); do
        SOCKET=$(sed 's/\x1b\[[0-9;]*m//g' "$LOG" | grep -o 'socket="[^"]*"' | head -1 |
            cut -d'"' -f2)
        [ -n "$SOCKET" ] && break
        kill -0 "$TIMEOUT_PID" 2> /dev/null || break
        sleep 0.1
    done
    if [ -n "$SOCKET" ] && [ -n "$FIREFOX" ]; then
        # The protections live in one place: start_firefox (tools/measure/common.sh).
        source "$ROOT/tools/measure/common.sh"
        SASH_SOCKET=$SOCKET
        echo "== starting Firefox on $SOCKET through start_firefox" >&3
        FFLOG=/dev/fd/3 start_firefox about:blank
        CLIENT_PID=${PIDS[-1]}
    elif [ -n "$SOCKET" ]; then
        CONFIG=$(mktemp -d)
        echo "== starting the client on $SOCKET (XDG_CONFIG_HOME=$CONFIG)" >&3
        WAYLAND_DISPLAY="$SOCKET" XDG_CONFIG_HOME="$CONFIG" "${CLIENT[@]}" >&3 2>&3 &
        CLIENT_PID=$!
    else
        echo "== no socket found in the log; the client is not started" >&3
    fi
fi

wait "$TIMEOUT_PID"
STATUS=$?
if [ -n "$CLIENT_PID" ] && [ -n "$FIREFOX" ]; then
    # Firefox lost its compositor; give it a moment, then stop_all ends it by its
    # recorded PID and removes the throwaway profile.
    sleep 1
    stop_all
elif [ -n "$CLIENT_PID" ]; then
    # The client lost its compositor; give it a moment, then end it (our own PID).
    sleep 1
    kill "$CLIENT_PID" 2> /dev/null
    wait "$CLIENT_PID" 2> /dev/null
    rm -rf -- "$CONFIG"
fi
[ -n "$PORTAL" ] && set_portal_desktop "$PREVIOUS_DESKTOP"
case $STATUS in
    0) MEANING="sash-wm quit by itself (Super+Shift+E or --exit-after)" ;;
    124) MEANING="sash-wm did not quit in time: timeout sent SIGTERM" ;;
    137) MEANING="sash-wm had to be killed (SIGKILL)" ;;
    *) MEANING="sash-wm exited with status $STATUS" ;;
esac
echo "== exit status $STATUS: $MEANING" >&3
exec 3>&-
wait "$WRITER"
rm -f "$PIDFILE"
sync "$LOG" 2> /dev/null

echo
echo "Exit status $STATUS: $MEANING"
echo "Log: $LOG ($(wc -l < "$LOG") lines)"
