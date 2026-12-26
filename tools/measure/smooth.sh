#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# The load test of "Keep the desktop smooth" (docs/plan.md): does a stand-in desktop keep
# its 240 ticks a second beside a memory hog, and which part of the reserve does it?
# Nothing of Sash runs and nothing of the session is changed: everything happens in a slice
# made for the test (sashtest.slice) in your own user manager, with no root, and that slice
# cannot use more than MAX of memory, SWAP of swap, four processors and 200 tasks.
#
# RUN IT ONLY WITH THE OWNER'S WORD, with nothing important open and no build running. It
# reads the disk hard for up to 60 s a run (about 30 runs, 35 minutes in all) and writes
# one made-up 6 GiB file to ~/.cache/sash/smooth, which it removes again.
#
# It refuses to start with less than 8 GiB of memory available or a compiler running, and
# stops everything by itself when the pressure (full, avg10) of the whole computer's memory,
# or of the memory or the disk in a login session of yours, passes 10 (PROPOSAL). Ctrl+C
# stops it the same way. If it is killed: systemctl --user stop sashtest.slice
#
# Arms: idle      the desktop alone
#       together  the desktop and the hog in one control group (how it was)
#       separate  a control group each
#       high      separate, and MemoryHigh on the hog's
#       min       separate, and MemoryMin on the desktop's
#       all       separate, MemoryHigh and MemoryMin
#
# Each desk line ends with left_min_mib, the least that was left for the desktop beside
# everything else in the slice, and kept_min_mib, the least of it that was in memory. The
# first line is about this computer as it is now, only read: what the real limit leaves for
# Sash and everything else that is no app of its.
#
# Usage: tools/measure/smooth.sh --run [RUNS] [SECONDS]     (5 and 45 by default)
#        tools/measure/smooth.sh --dry-run                  only says what it would start
set -euo pipefail
cd "$(dirname "$0")/../.."

MAX=4G SWAP=1G HIGH=3500M MIN=256M
SLICE=sashtest.slice
NEEDS_KIB=$((8 * 1024 * 1024))
STOP_AT=10
ARMS=(idle together separate high min all)

mode=${1:-}
runs=${2:-5}
secs=${3:-45}
case $mode in
    --run | --dry-run) ;;
    *) sed -n '3,36p' "$0" | sed 's/^# \{0,1\}//'; exit 2 ;;
esac
[[ $runs =~ ^[1-9]$ && $secs =~ ^[1-9][0-9]?$ && $secs -le 60 ]] || {
    echo "RUNS is 1 to 9 and SECONDS 1 to 60" >&2
    exit 2
}
[ "$(id -u)" != 0 ] || { echo "Not as root." >&2; exit 1; }

dir=${XDG_CACHE_HOME:-$HOME/.cache}/sash/smooth
load=$dir/smooth-load

# Every unit of the test: limited in time, never restarted, gone when it ends. A unit in a
# slice under sashtest.slice is under its limits too.
unit() { # NAME SLICE [PROPERTY...] -- COMMAND...
    local name=$1 slice=$2 props=()
    shift 2
    while [ "$1" != -- ]; do props+=(-p "$1"); shift; done
    shift
    local line=(systemd-run --user --quiet --collect --pipe --wait --unit "$name"
        --slice "$slice" -p RuntimeMaxSec=90 -p OOMPolicy=continue "${props[@]}" -- "$@")
    if [ "$mode" = --dry-run ]; then
        printf '%q ' "${line[@]}"
        echo
    else
        "${line[@]}"
    fi
}

limits() {
    local line=(systemctl --user set-property --runtime "$SLICE" MemoryMax=$MAX
        MemorySwapMax=$SWAP CPUQuota=400% TasksMax=200 MemoryMin=$MIN
        ManagedOOMSwap=auto ManagedOOMMemoryPressure=auto)
    if [ "$mode" = --dry-run ]; then
        echo "${line[*]}"
        return
    fi
    "${line[@]}"
    systemctl --user start "$SLICE"
    # Nothing starts before the limits are seen in the kernel.
    local group
    group=/sys/fs/cgroup$(systemctl --user show -P ControlGroup "$SLICE")
    [ "$(cat "$group/memory.max")" = $((4 * 1024 * 1024 * 1024)) ] &&
        [ "$(cat "$group/memory.swap.max")" = $((1024 * 1024 * 1024)) ] ||
        { echo "The limits did not take hold; nothing was started." >&2; exit 1; }
}

stop_all() {
    trap - EXIT INT TERM
    [ -z "${watcher:-}" ] || kill "$watcher" 2> /dev/null || true
    systemctl --user stop "$SLICE" 2> /dev/null || true
    systemctl --user revert "$SLICE" 2> /dev/null || true
    rm -f -- "$dir/model" "$dir/desk" "$load"
    rmdir "$dir" 2> /dev/null || true
}

# As sash-shell's reserve.rs: a tenth, at most 3 GiB. Apps started before Sash made groups
# for them count as outside; the figures are right after a login with the switch on.
computer() {
    local group stat=/dev/null
    group=$(systemctl --user show -P ControlGroup sashapps.slice 2> /dev/null || true)
    [ -z "$group" ] || [ ! -r "/sys/fs/cgroup$group/memory.stat" ] || stat=/sys/fs/cgroup$group/memory.stat
    awk '
        FILENAME == "/proc/meminfo" && /^MemTotal:/ { total = $2 / 1024 }
        FILENAME == "/proc/meminfo" && /^MemAvailable:/ { free = $2 / 1024 }
        FILENAME != "/proc/meminfo" && ($1 == "anon" || $1 == "shmem") { apps += $2 / 1048576 }
        END {
            keep = total / 10; if (keep > 3072) keep = 3072
            outside = total - free - apps
            printf "computer total_mib=%d apps_limit_mib=%d apps_use_mib=%d", total, total - keep, apps
            printf " outside_use_mib=%d left_at_the_limit_mib=%d\n", outside, keep - outside
        }' /proc/meminfo "$stat"
}

available() { awk '/^MemAvailable:/ { print $2 }' /proc/meminfo; }

# The highest of the computer's memory pressure and the login sessions' memory and disk
# pressure. The test itself is in none of the sessions, and the computer's own disk figure is
# mostly the test's.
SESSIONS=/sys/fs/cgroup/user.slice/user-$(id -u).slice
full() {
    { cat /proc/pressure/memory "$SESSIONS"/session-*.scope/{memory,io}.pressure 2> /dev/null || true; } |
        sed -n 's/^full avg10=\([0-9]*\).*/\1/p' | sort -n | tail -1
}

arm() {
    local desk=("$load" desk "$dir/desk" "$secs") hog=("$load" hog "$dir/model" "$secs")
    local desk_props=() hog_props=()
    case $1 in
        idle) unit sashtest-desk "$SLICE" -- "${desk[@]}"; return ;;
        together)
            unit sashtest-both "$SLICE" -- "$load" both "$dir/desk" "$dir/model" "$secs"
            return ;;
        high) hog_props=(MemoryHigh=$HIGH) ;;
        min) desk_props=(MemoryMin=$MIN) ;;
        all) hog_props=(MemoryHigh=$HIGH) desk_props=(MemoryMin=$MIN) ;;
    esac
    if [ "$mode" = --dry-run ]; then
        unit sashtest-hog "$SLICE" "${hog_props[@]}" -- "${hog[@]}"
        unit sashtest-desk "$SLICE" "${desk_props[@]}" -- "${desk[@]}"
        return
    fi
    unit sashtest-hog "$SLICE" "${hog_props[@]}" -- "${hog[@]}" &
    local other=$!
    unit sashtest-desk "$SLICE" "${desk_props[@]}" -- "${desk[@]}"
    wait "$other" || true
}

if [ "$mode" = --dry-run ]; then
    computer
    limits
    unit sashtest-make "$SLICE" -- "$load" make "$dir/desk" 100
    unit sashtest-make "$SLICE" -- "$load" make "$dir/model" 6144
    for a in "${ARMS[@]}"; do echo "== $a"; arm "$a"; done
    exit 0
fi

[ "$(available)" -ge "$NEEDS_KIB" ] || { echo "Less than 8 GiB of memory is available." >&2; exit 1; }
if [ -n "$(ps -eo comm= | grep -xE 'cargo|rustc|cc1plus|ld' || true)" ]; then
    echo "A build is running; try again when it is done." >&2
    exit 1
fi
if systemctl --user is-active --quiet "$SLICE"; then
    echo "$SLICE is there already: another run, or one that was killed (see above)." >&2
    exit 1
fi
mkdir -p "$dir"
[ "$(df --output=avail -k "$dir" | tail -1)" -ge $((20 * 1024 * 1024)) ] ||
    { echo "Less than 20 GiB is free on the disk." >&2; exit 1; }
trap 'stop_all; exit 1' INT TERM
trap stop_all EXIT
rustc --edition 2024 -O -o "$load" tools/measure/smooth-load.rs
limits
computer
main=$$
(
    while sleep 1; do
        if [ "$(full)" -ge "$STOP_AT" ]; then
            echo "The computer's memory or the session's disk pressure passed $STOP_AT: stopping." >&2
            systemctl --user stop "$SLICE"
            kill -TERM "$main"
            exit
        fi
    done
) &
watcher=$!
unit sashtest-make "$SLICE" -- "$load" make "$dir/desk" 100
unit sashtest-make "$SLICE" -- "$load" make "$dir/model" 6144
for run in $(seq "$runs"); do
    for a in $(shuf -e "${ARMS[@]}"); do
        while read -r line; do echo "run=$run arm=$a $line"; done < <(arm "$a")
        sleep 5
    done
done
