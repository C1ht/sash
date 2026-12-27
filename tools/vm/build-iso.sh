#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Builds sash-wm (release, debug, and debug with the debug-record feature), sash-shell,
# sash-settings, sash-files, sash-software, sash-text-editor, sash-gallery, sash-system-monitor, sash-calculator, sash-calendar, sash-terminal and sash-dm (release) in a debian:trixie container from the working tree's
# sources, and an ISO with the binaries and the guest scripts for the test VM.
# Usage: tools/vm/build-iso.sh OUTDIR   (writes OUTDIR/sash.iso)
set -eu
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
OUT=$(realpath "$1")
SRC=$(mktemp -d)
ISO_DIR=$(mktemp -d)
cp -r "$ROOT"/Cargo.toml "$ROOT"/Cargo.lock "$ROOT"/rust-toolchain.toml "$ROOT"/sash-wm \
    "$ROOT"/sash-ui "$ROOT"/sash-text "$ROOT"/sash-theme "$ROOT"/sash-shell \
    "$ROOT"/sash-settings "$ROOT"/sash-files "$ROOT"/sash-software "$ROOT"/sash-text-editor \
    "$ROOT"/sash-gallery "$ROOT"/sash-system-monitor "$ROOT"/sash-calculator "$ROOT"/sash-calendar "$ROOT"/sash-terminal "$ROOT"/sash-dm \
    "$ROOT"/protocols "$ROOT"/third_party "$SRC"/
podman run --rm -v "$SRC":/src:ro,Z -v "$ISO_DIR":/out:Z docker.io/library/debian:trixie bash -c '
set -eo pipefail
apt-get update -qq
DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends build-essential \
    pkg-config curl ca-certificates libxkbcommon-dev libwayland-client0 libseat-dev \
    libinput-dev libudev-dev libgbm-dev libpam0g-dev \
    libpipewire-0.3-dev libspa-0.2-dev libclang-dev \
    libgstreamer1.0-dev libgstreamer-plugins-base1.0-dev > /dev/null
curl -sSf https://sh.rustup.rs | sh -s -- -y -q --default-toolchain none --profile minimal \
    > /dev/null 2>&1
. "$HOME/.cargo/env"
cp -r /src /work && cd /work
# -p sash-wm: a workspace build would unify features with those of sash-ui (M17 E2).
cargo build --locked --release -p sash-wm 2>&1 | tail -1
cargo build --locked -p sash-wm 2>&1 | tail -1
cp target/release/sash-wm /out/sash-wm-release
cp target/debug/sash-wm /out/sash-wm-debug
cargo build --locked -p sash-wm --features debug-record 2>&1 | tail -1
cp target/debug/sash-wm /out/sash-wm-debug-record
# The shell, Settings, Files, Software, the Text Editor, Gallery, System monitor, Calculator and Calendar (release), each built on its own (-p): what sash-wm starts
# from /usr/bin.
cargo build --locked --release -p sash-shell 2>&1 | tail -1
cargo build --locked --release -p sash-settings 2>&1 | tail -1
cargo build --locked --release -p sash-files 2>&1 | tail -1
cargo build --locked --release -p sash-software 2>&1 | tail -1
cargo build --locked --release -p sash-text-editor 2>&1 | tail -1
cargo build --locked --release -p sash-gallery 2>&1 | tail -1
cargo build --locked --release -p sash-system-monitor 2>&1 | tail -1
cargo build --locked --release -p sash-calculator 2>&1 | tail -1
cargo build --locked --release -p sash-calendar 2>&1 | tail -1
cargo build --locked --release -p sash-terminal 2>&1 | tail -1
cargo build --locked --release -p sash-dm 2>&1 | tail -1
cp target/release/sash-shell target/release/sash-settings target/release/sash-files \
    target/release/sash-software target/release/sash-text-editor target/release/sash-gallery \
    target/release/sash-system-monitor target/release/sash-calculator target/release/sash-calendar target/release/sash-terminal \
    target/release/sash-dm /out/
' 2>&1 | grep -v '^info:\|^warn:'
cp "$ROOT"/tools/vm/*.sh "$ROOT"/tools/vm/tray-item.py "$ROOT"/tools/stage-c.sh "$ROOT"/tools/drm-probe.py "$ISO_DIR"/
xorriso -as mkisofs -quiet -R -J -V SASH -o "$OUT/sash.iso" "$ISO_DIR"
rm -rf -- "$SRC" "$ISO_DIR"
echo "wrote $OUT/sash.iso"
