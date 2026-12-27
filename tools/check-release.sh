#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Fails if debug-only code (offscreen capture, synthetic input, the --mode flag, mode
# fault injection, debug recording) is in the release binary, or if a release build
# with the debug-record feature compiles at all.
# Builds the release binary first. Usage: tools/check-release.sh

set -euo pipefail
cd "$(dirname "$0")/.."

# Crate boundaries (owner, M17): no sash-ui in sash-wm's normal or build tree.
tools/check-deps.sh

cargo build --release --locked -p sash-wm
bin=target/release/sash-wm

# Strings and symbol paths only the debug-only modules contain.
markers=(
    SASH_CAPTURE_DIR
    sash-wm-capture-
    sash-wm-input-
    "sash_wm::capture"
    "sash_wm::synthetic"
    "synthetic input"
    "--mode takes WxH@R"
    "--mode: only the requested mode is tried"
    "[--mode WxH@R]"
    SASH_DEBUG_REJECT_MODES
    SASH_DEBUG_REJECT_ALL_MODES
    "fault injection"
    SASH_DEBUG_RECORD
    SASH_DEBUG_KEYS
    "DEBUG RECORDING"
    "sash_wm::record"
    "debug bundle"
    # M11a: the debug-only cursor theme override (XCURSOR_THEME and XCURSOR_SIZE
    # themselves are in every build: winit's client-side cursor code reads them) and
    # the renderer fault injection.
    "cursor theme override"
    SASH_DEBUG_FAIL_SWAPS
    SASH_DEBUG_CONTEXT_LOST
    SASH_DEBUG_STOP_FLIPS
    # The shell's test client (the window list, sash_shell_v1, activation) exists in
    # test builds only (it replaced M13a's stand-in privileged global).
    "shell test client (tests only)"
    # The debug-only program directory override (programs.rs).
    SASH_DEBUG_PROGRAM_DIR
    # M15: the title size override exists in debug builds only.
    SASH_DEBUG_FONT_PX
    # M18a: the gap and corner radius overrides exist in debug builds only (M15b's
    # SASH_DEBUG_GAP_PX is removed; it must not come back in any build).
    SASH_DEBUG_GAP_PX
    SASH_DEBUG_OUTER_GAP_PX
    SASH_DEBUG_INNER_GAP_PX
    SASH_DEBUG_RADIUS_PX
    # M19a: the focus-follows-cursor override exists in debug builds only.
    SASH_DEBUG_FOCUS_FOLLOWS_POINTER
    # Scale S1 (owner, 2026-12-17): the output scale override exists in debug builds only.
    SASH_DEBUG_SCALE
    # Multi-monitor M1: the nested window split into outputs, debug builds only.
    SASH_DEBUG_OUTPUTS
    # M13b: the layer-shell test client exists in test builds only.
    "layer-shell test client (tests only)"
    # M17: sash-ui is a test-only dev-dependency: neither its code nor the test panel.
    "sash-ui test panel (tests only)"
    "sash_ui::"
    "the compositor offers no wl_shm ABGR8888"
)
found=0
for marker in "${markers[@]}"; do
    if grep -aqF -- "$marker" "$bin"; then
        echo "FAIL: release binary contains debug-only marker: $marker"
        found=1
    fi
done
if [ "$found" -ne 0 ]; then
    exit 1
fi

# The shell reads the program directory override too (the Settings button), in debug
# builds only: absent from its release binary, present in its debug one (control).
cargo build --release --locked -p sash-shell
if grep -aqF -- SASH_DEBUG_PROGRAM_DIR target/release/sash-shell; then
    echo "FAIL: release sash-shell contains debug-only marker: SASH_DEBUG_PROGRAM_DIR"
    exit 1
fi
cargo build --locked -p sash-shell
if ! grep -aqF -- SASH_DEBUG_PROGRAM_DIR target/debug/sash-shell; then
    echo "FAIL: control: debug sash-shell lacks SASH_DEBUG_PROGRAM_DIR, the check is stale"
    exit 1
fi

# The release binary refuses --mode as an unknown argument (argument parsing comes before
# anything else: nothing is opened).
refused=$("$bin" --mode 1x1@1 2>&1 || true)
if ! grep -qF "unknown argument --mode" <<< "$refused"; then
    echo "FAIL: release binary accepts --mode"
    exit 1
fi

# The login screen (owner, 2026-12-16): the release sash-wm refuses --exit-after with
# --greeter (the watchdog is a debug-build flag), and the release sash-greeter (built
# with sash-shell above) holds none of its tests' markers. The
# release sash-dm holds none of its tests' fakes, and refuses to run as anyone but root
# (nothing is opened before that check).
refused=$("$bin" --greeter --exit-after 5 2>&1 || true)
if ! grep -qF -- "--exit-after exists in debug builds only" <<< "$refused"; then
    echo "FAIL: release binary accepts --exit-after with --greeter"
    exit 1
fi
for marker in "leak child done" "the greeter sent something odd" "MARKER-" SASH_DEBUG_PROGRAM_DIR; do
    if grep -aqF -- "$marker" target/release/sash-greeter; then
        echo "FAIL: release sash-greeter contains test-only marker: $marker"
        exit 1
    fi
done

cargo build --release --locked -p sash-dm
for marker in "sash-dm did not end" "the account is locked" "nobody-here" "SASH_DEBUG_"; do
    if grep -aqiF -- "$marker" target/release/sash-dm; then
        echo "FAIL: release sash-dm contains test-only marker: $marker"
        exit 1
    fi
done
if [ "$(id -u)" != 0 ]; then
    refused=$(target/release/sash-dm 2>&1 || true)
    if ! grep -qF "must be started by systemd as root" <<< "$refused"; then
        echo "FAIL: release sash-dm runs as an ordinary user"
        exit 1
    fi
fi

# The window of all parts (sash-ui/examples/components; owner, 2026-12-26) is in no program,
# and the installer, which takes programs only, does not name it.
parts="All parts of sash-ui (never installed)"
cargo build --release --locked --workspace --bins
programs=$(cargo metadata --locked --no-deps --format-version 1 | python3 -I -c 'import sys, json
for p in json.load(sys.stdin)["packages"]:
    for t in p["targets"]:
        if "bin" in t["kind"]: print(t["name"])')
for program in $programs; do
    if grep -aqF -- "$parts" "target/release/$program"; then
        echo "FAIL: release $program contains the window of all parts"
        exit 1
    fi
    if grep -aqF -- "$parts" "target/debug/$program" 2> /dev/null; then
        echo "FAIL: debug $program contains the window of all parts"
        exit 1
    fi
done
if grep -qE "examples|components" tools/install-sash.sh; then
    echo "FAIL: tools/install-sash.sh names an example"
    exit 1
fi
# Control: the window itself has the marker; and built for release it does not open.
cargo build --locked -p sash-ui --example components
if ! grep -aqF -- "$parts" target/debug/examples/components; then
    echo "FAIL: control: the window of all parts lacks its marker, the check is stale"
    exit 1
fi

# Debug recording cannot be built into a release binary: the build must fail.
if cargo build --release --locked -p sash-wm --features debug-record > /dev/null 2>&1; then
    echo "FAIL: a release build with --features debug-record compiled"
    exit 1
fi

# Control: the same markers must be found in a debug build, or the check proves nothing.
cargo build --locked -p sash-wm
for marker in SASH_CAPTURE_DIR sash-wm-input- "--mode takes WxH@R" \
    "--mode: only the requested mode is tried" SASH_DEBUG_REJECT_MODES \
    SASH_DEBUG_REJECT_ALL_MODES "fault injection" SASH_DEBUG_FONT_PX \
    SASH_DEBUG_OUTER_GAP_PX SASH_DEBUG_INNER_GAP_PX SASH_DEBUG_RADIUS_PX \
    SASH_DEBUG_FOCUS_FOLLOWS_POINTER SASH_DEBUG_PROGRAM_DIR SASH_DEBUG_SCALE \
    SASH_DEBUG_OUTPUTS; do
    if ! grep -aqF -- "$marker" target/debug/sash-wm; then
        echo "FAIL: control: debug binary lacks $marker, the check is stale"
        exit 1
    fi
done
# Control for the shell test client: it is in the test binary, and in no sash-wm
# binary (not even a debug one).
test_bin=$(cargo test --locked -p sash-wm --bin sash-wm --no-run --message-format=json 2> /dev/null |
    python3 -I -c 'import sys, json
for line in sys.stdin:
    m = json.loads(line)
    if m.get("reason") == "compiler-artifact" and m.get("profile", {}).get("test") and m.get("executable"):
        print(m["executable"])' | head -1)
if ! grep -aqF -- "shell test client (tests only)" "$test_bin"; then
    echo "FAIL: control: the test binary lacks the shell test client marker, the check is stale"
    exit 1
fi
if grep -aqF -- "shell test client (tests only)" target/debug/sash-wm; then
    echo "FAIL: the debug sash-wm binary contains the test-only shell test client"
    exit 1
fi
# Control for the layer-shell test client and sash-ui's test panel (M17): their markers
# are in the test binary, and in no sash-wm binary.
for marker in "layer-shell test client (tests only)" "sash-ui test panel (tests only)" \
    "sash_ui::" "the compositor offers no wl_shm ABGR8888"; do
    if ! grep -aqF -- "$marker" "$test_bin"; then
        echo "FAIL: control: the test binary lacks $marker, the check is stale"
        exit 1
    fi
    if grep -aqF -- "$marker" target/debug/sash-wm; then
        echo "FAIL: the debug sash-wm binary contains test-only code ($marker)"
        exit 1
    fi
done
# Control for the recorder: its markers are in a debug build with the feature.
cargo build --locked -p sash-wm --features debug-record
for marker in SASH_DEBUG_RECORD SASH_DEBUG_KEYS "DEBUG RECORDING" "sash_wm::record" "debug bundle"; do
    if ! grep -aqF -- "$marker" target/debug/sash-wm; then
        echo "FAIL: control: the debug-record build lacks $marker, the check is stale"
        exit 1
    fi
done
# Leave the default debug build in target/debug.
cargo build --locked -p sash-wm

# glibc floor (owner, after M15): the shipped binary is the one built in the
# debian:trixie container (tools/vm/build-iso.sh puts it in the VM's ISO); its floor may
# not pass GLIBC_2.41. The host's release build is reported only (a newer host glibc
# versions some symbols newer). SASH_TRIXIE_RELEASE=<path> names the trixie binary;
# by default it is taken from ~/.cache/sash/vm/sash.iso.
floor() { objdump -T "$1" | grep -o 'GLIBC_[0-9.]*' | sort -Vu | tail -1; }
echo "glibc floor, host release build (reported only): $(floor "$bin")"
trixie=${SASH_TRIXIE_RELEASE:-}
iso=$HOME/.cache/sash/vm/sash.iso
if [ -z "$trixie" ] && [ -f "$iso" ] && command -v xorriso > /dev/null; then
    extracted=$(mktemp -d)
    trap 'rm -rf -- "$extracted"' EXIT
    if xorriso -osirrox on -indev "$iso" -extract /sash-wm-release "$extracted/sash-wm" \
        > /dev/null 2>&1; then
        trixie=$extracted/sash-wm
        echo "trixie release build: from $iso ($(date -r "$iso" '+%Y-%m-%d %H:%M'))"
    fi
fi
if [ -z "$trixie" ]; then
    echo "SKIPPED: glibc floor of the trixie build (no build: run tools/vm/build-iso.sh)"
else
    trixie_floor=$(floor "$trixie")
    echo "glibc floor, trixie release build: $trixie_floor (limit GLIBC_2.41)"
    if [ "$(printf '%s\nGLIBC_2.41\n' "$trixie_floor" | sort -V | tail -1)" != GLIBC_2.41 ]; then
        echo "FAIL: the trixie release build needs $trixie_floor, above GLIBC_2.41"
        exit 1
    fi
fi

echo "ok: release binary has no debug-only capture, synthetic input, --mode, fault injection, title size and gap overrides or debug recording code; the program directory override; the test-only shell test client, layer-shell test client and sash-ui test panel are in tests only"
