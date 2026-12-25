#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# For login.py: builds what a login needs (sash-wm, sash-shell with sash-greeter, sash-dm;
# release) from a commit in a debian:trixie container, and puts it with its data files and
# the guest scripts on an ISO. Compiled dependencies are kept in OUTDIR/build for the next
# time.
# Usage: tools/vm/login-build.sh OUTDIR NAME [COMMIT]   (writes OUTDIR/NAME.iso; HEAD)
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
mkdir -p "$1/build"
OUT=$(realpath "$1")
SRC=$(mktemp -d)
ISO_DIR=$(mktemp -d)
trap 'rm -rf -- "$SRC" "$ISO_DIR"' EXIT
git -C "$ROOT" archive "${3:-HEAD}" | tar -x -C "$SRC"
podman run --rm -v "$SRC":/src:ro -v "$ISO_DIR":/out -v "$OUT/build":/build \
    docker.io/library/debian:trixie bash -c '
set -eo pipefail
apt-get update -qq
DEBIAN_FRONTEND=noninteractive apt-get install -y -qq --no-install-recommends build-essential \
    pkg-config curl ca-certificates libxkbcommon-dev libwayland-client0 libseat-dev \
    libinput-dev libudev-dev libgbm-dev libpam0g-dev \
    libpipewire-0.3-dev libspa-0.2-dev libclang-dev > /dev/null
export CARGO_HOME=/build/cargo RUSTUP_HOME=/build/rustup CARGO_TARGET_DIR=/build/target
[ -x /build/cargo/bin/cargo ] || curl -sSf https://sh.rustup.rs |
    sh -s -- -y -q --default-toolchain none --profile minimal > /dev/null 2>&1
. /build/cargo/env
# At a fixed place, with fresh times: cargo then sees what another commit changed.
cp -r /src /work && cd /work
for package in sash-wm sash-shell sash-dm; do
    cargo build --locked --release -p "$package" --bins 2>&1 | tail -1
done
# sash-dm'"'"'s tests too: tools/check-terminals.sh runs one of them.
cargo test --locked -p sash-dm --bin sash-dm --no-run --message-format=json 2>/dev/null |
    sed -n "s/.*\"executable\":\"\([^\"]*\)\".*/\1/p" | tail -n 1 |
    xargs -I{} cp {} /out/sash-dm-tests
cd /build/target/release
cp sash-wm sash-shell sash-greeter sash-dm /out/
'
cp -r "$SRC/data" "$ISO_DIR/data"
echo "${3:-HEAD}: $(git -C "$ROOT" rev-parse "${3:-HEAD}")" > "$ISO_DIR/commit"
xorriso -as mkisofs -quiet -R -J -joliet-long -V SASH -o "$OUT/$2.iso" "$ISO_DIR"
echo "wrote $OUT/$2.iso ($(cat "$ISO_DIR/commit"))"
