#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# The GTK theme probe (docs/gtk-theme-investigation.md, step 1). Nothing reaches the
# owner's display, dconf, home or session bus:
# - the compositor is the headless harness (the ignored test gtk_probe);
# - a private dbus-daemon with no activatable services, and a stand-in portal on it;
# - HOME and every XDG_*_HOME in OUT_DIR, GSettings in memory, no accessibility bus.
# Each case runs probe.py with GTK 3 or 4 and prints what GTK read. The last case keeps
# its windows open; the harness then writes their buffers as PNGs to OUT_DIR (look at
# each before keeping any). Only PIDs started here are signalled.
# Usage: [PROBE_THEME=Sash PROBE_SCHEME=2] [PROBE_CASES=file] tools/gtk-theme/run-probe.sh OUT_DIR [THEME_ROOT]
#   PROBE_THEME, PROBE_SCHEME: what the stand-in portal answers (default Sash-dark, 1 =
#   dark); PROBE_CASES: a file of run_case lines run instead of the built-in cases.
#   PROBE_ICON_THEME: the icon-theme it answers (default: none, NotFound).
#   tools/gtk-theme/icon-cases.sh is such a file, for Sash's icon theme.
#   THEME_ROOT: a folder holding themes/<name>/gtk-{3,4}.0 (default: data/gtk).
set -u
root=$(cd "$(dirname "$0")/../.." && pwd)
here="$root/tools/gtk-theme"
out=${1:?usage: run-probe.sh OUT_DIR [THEME_ROOT]}
themes=${2:-"$root/data/gtk"}
mkdir -p "$out"
out=$(cd "$out" && pwd)
rm -f "$out/socket" "$out/stop"
pids=()
cleanup() {
    local i
    touch "$out/stop"
    for ((i = ${#pids[@]} - 1; i >= 0; i--)); do
        kill "${pids[i]}" 2> /dev/null
        wait "${pids[i]}" 2> /dev/null
    done
}
trap cleanup EXIT

# A throwaway home.
home="$out/home"
rm -rf "$home"
mkdir -p "$home/config" "$home/data/themes" "$home/cache" "$home/state"
cp -r "$themes"/. "$home/data/" 2> /dev/null || true
cp -r "$root/data/icons" "$home/data/icons"

# A private bus: no service directories, so nothing is activated on it.
cat > "$out/bus.conf" << EOF
<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN"
 "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig>
  <type>session</type>
  <listen>unix:path=$out/bus</listen>
  <policy context="default">
    <allow send_destination="*" eavesdrop="true"/>
    <allow eavesdrop="true"/>
    <allow own="*"/>
  </policy>
</busconfig>
EOF
rm -f "$out/bus"
dbus-daemon --config-file="$out/bus.conf" --nofork --nopidfile > "$out/bus.log" 2>&1 &
pids+=("$!")
for _ in $(seq 50); do [ -S "$out/bus" ] && break; sleep 0.1; done
bus="unix:path=$out/bus"

common_env=(
    env -i
    PATH=/usr/bin:/bin
    HOME="$home"
    XDG_CONFIG_HOME="$home/config"
    XDG_DATA_HOME="$home/data"
    XDG_CACHE_HOME="$home/cache"
    XDG_STATE_HOME="$home/state"
    XDG_DATA_DIRS=/usr/share
    XDG_RUNTIME_DIR="$XDG_RUNTIME_DIR"
    DBUS_SESSION_BUS_ADDRESS="$bus"
    GSETTINGS_BACKEND=memory
    NO_AT_BRIDGE=1
    GTK_A11Y=none
    GIO_USE_VFS=local
    GDK_BACKEND=wayland
    GSK_RENDERER=cairo
    LANG=C.UTF-8
)

# The stand-in portal, fed through a fifo.
rm -f "$out/portal.in"
mkfifo "$out/portal.in"
"${common_env[@]}" python3 -I "$here/stand-in-portal.py" "${PROBE_THEME:-Sash-dark}" "${PROBE_SCHEME:-1}" "${PROBE_ICON_THEME:-}" \
    < "$out/portal.in" > "$out/portal.log" 2>&1 &
pids+=("$!")
exec 7> "$out/portal.in"
for _ in $(seq 50); do grep -q ready "$out/portal.log" 2> /dev/null && break; sleep 0.1; done

# The compositor.
SASH_GTK_PROBE_OUT=$out cargo test --manifest-path "$root/Cargo.toml" -q -p sash-wm \
    gtk_probe -- --ignored --nocapture > "$out/harness.log" 2>&1 &
pids+=("$!")
harness=$!
for _ in $(seq 1800); do [ -s "$out/socket" ] && break; sleep 0.2; done
socket=$(cat "$out/socket")
echo "harness socket: $socket"

# case NAME MAJOR SECONDS [VAR=VALUE...] -- [CSS...]
run_case() {
    local name=$1 major=$2 seconds=$3
    shift 3
    local vars=()
    while [ $# -gt 0 ] && [ "$1" != -- ]; do vars+=("$1"); shift; done
    [ "${1:-}" = -- ] && shift
    echo "== $name"
    "${common_env[@]}" WAYLAND_DISPLAY="$socket" WAYLAND_DEBUG=client "${vars[@]}" \
        python3 -I "$here/probe.py" "$major" "$seconds" "$@" \
        > "$out/$name.out" 2> "$out/$name.err"
    grep -E '^gtk[34] ' "$out/$name.out"
    grep -oE 'org_kde_kwin_server_decoration[a-z_]*#[0-9]+\.[a-z_]+\([^)]*\)' "$out/$name.err" \
        | sort | uniq -c
    grep -iE 'warn|critical|theme parsing|unknown debug' "$out/$name.err" \
        | grep -v '^\[' | sort | uniq -c | head -20
}

if [ -n "${PROBE_CASES:-}" ]; then
    # shellcheck disable=SC1090
    source "$PROBE_CASES"
else
    run_case gtk3-plain 3 2
    printf '[Settings]\ngtk-theme-name=Sash\ngtk-decoration-layout=close,maximize,minimize:\n' \
        > "$out/settings.ini"
    mkdir -p "$home/config/gtk-3.0"
    cp "$out/settings.ini" "$home/config/gtk-3.0/settings.ini"
    run_case gtk3-settings-ini 3 2
    rm -f "$home/config/gtk-3.0/settings.ini"
    run_case gtk3-use-portal 3 2 GTK_USE_PORTAL=1
    run_case gtk3-debug-portals 3 2 GDK_DEBUG=portals
    run_case gtk4-plain 4 2
    run_case gtk4-debug-portals 4 2 GDK_DEBUG=portals
    run_case gtk4-use-portal 4 2 GTK_USE_PORTAL=1 GDK_DEBUG=portals
    # Live: the theme and the button layout change while the app runs.
    ( sleep 2; echo "set org.gnome.desktop.interface gtk-theme Sash-blue" >&7
      echo "set org.gnome.desktop.wm.preferences button-layout :minimize,close" >&7 ) &
    run_case gtk3-live 3 4 GTK_USE_PORTAL=1
    ( sleep 2; echo "set org.gnome.desktop.interface gtk-theme Sash-dark" >&7
      echo "set org.gnome.desktop.wm.preferences button-layout close,maximize,minimize:" >&7 ) &
    run_case gtk4-live 4 4 GDK_DEBUG=portals
fi

touch "$out/stop"
wait "$harness"
grep -E '^window ' "$out/harness.log"
