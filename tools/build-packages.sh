#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Builds Sash's Arch packages from a commit, in a clean container (podman without root),
# for any x86-64 processor. Installs nothing and signs nothing. The container gets the
# commit's files read-only and no network while it builds; only the downloads before that
# (packaging/arch/Containerfile, the crates of Cargo.lock) have one.
# Usage: tools/build-packages.sh OUTDIR [COMMIT]   (HEAD; OUTDIR must be new or empty)
# SASH_PACKAGES_CACHE: images and crates (~/.cache/sash/arch-packages).
# SASH_THROWAWAY_KEY=1: also builds sash-keyring from a key made for this run only and
# thrown away, to test that package. Never give those packages to anyone.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/.." && pwd)
CACHE=${SASH_PACKAGES_CACHE:-$HOME/.cache/sash/arch-packages}
COMMIT=$(git -C "$ROOT" rev-parse "${2:-HEAD}^{commit}")
mkdir -p "$1" "$CACHE/cargo"
OUT=$(realpath "$1")
[ -z "$(ls -A "$OUT")" ] || { echo "$OUT is not empty" >&2; exit 1; }
SRC=$(mktemp -d)
trap 'rm -rf -- "$SRC"' EXIT
git -C "$ROOT" archive "$COMMIT" packaging/arch rust-toolchain.toml Cargo.toml | tar -x -C "$SRC"
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$SRC/Cargo.toml" | head -1)
rust=$(sed -n 's/^channel = "\(.*\)"/\1/p' "$SRC/rust-toolchain.toml")
grep -qx "pkgver=$version" "$SRC/packaging/arch/PKGBUILD" ||
    { echo "PKGBUILD and Cargo.toml have different versions" >&2; exit 1; }
grep -qx "ARG RUST=$rust" "$SRC/packaging/arch/Containerfile" ||
    { echo "Containerfile and rust-toolchain.toml have different Rust versions" >&2; exit 1; }
git -C "$ROOT" archive --prefix="sash-$version/" -o "$SRC/packaging/arch/sash-$version.tar" "$COMMIT"

quiet() { nice -n 19 ionice -c 3 "$@"; }
pod() { quiet podman --root "$CACHE/storage" --runroot "${XDG_RUNTIME_DIR:-/tmp}/sash-arch" "$@"; }
pod build -q -t sash-arch-build "$SRC/packaging/arch"
run() {
    pod run --rm --userns=keep-id:uid=1000,gid=1000 --hostname sash-build \
        -v "$SRC/packaging/arch:/src:ro" -v "$CACHE/cargo:/build/cargo" -v "$OUT:/out" \
        -e CARGO_HOME=/build/cargo -e SASH_THROWAWAY_KEY="${SASH_THROWAWAY_KEY:-}" \
        -e SOURCE_DATE_EPOCH="$(git -C "$ROOT" log -1 --format=%ct "$COMMIT")" "$@"
}
run -e RUSTUP_TOOLCHAIN="$rust" sash-arch-build bash -euc '
    mkdir /build/fetch && tar -xf /src/sash-*.tar -C /build/fetch --strip-components=1
    cd /build/fetch && cargo fetch -q --locked'
start=$SECONDS
run --network=none sash-arch-build bash -euc '
    cp -r /src /build/packages && cd /build/packages
    if [ -n "$SASH_THROWAWAY_KEY" ]; then
        rm -rf keyring   # the real public key of the commit
        export GNUPGHOME=/build/throwaway && mkdir -m 700 "$GNUPGHOME" keyring
        gpg -q --batch --passphrase "" --quick-gen-key "THROWAWAY TEST KEY, never trust it" ed25519 sign 1d
        gpg --export > keyring/sash.gpg
        gpg --with-colons --list-keys | sed -n "s/^fpr:*\([^:]*\):/\1:4:/p" > keyring/sash-trusted
    fi
    export PACKAGER="The Sash Authors" PKGDEST=/out BUILDDIR=/build/work CARGO_NET_OFFLINE=true
    # As small as Arch makes its own packages.
    echo "COMPRESSZST=(zstd -c -T0 --ultra -20 -)" > ~/.makepkg.conf
    makepkg --noconfirm 2>&1 | tee /build/log | grep -E "^(==>|  ->|error|warning|    Finished)"
    [ "${PIPESTATUS[0]}" = 0 ] || { tail -40 /build/log; exit 1; }'
echo "$COMMIT" > "$OUT/COMMIT"
echo "commit $COMMIT, $((SECONDS - start)) s, in $OUT:"
(cd "$OUT" && sha256sum -- *.pkg.tar.zst | tee SHA256SUMS)
if [ -n "${SASH_THROWAWAY_KEY:-}" ]; then
    echo "With a THROWAWAY sash-keyring: for tests only."
elif [ ! -f "$SRC/packaging/arch/keyring/sash.gpg" ]; then
    echo "NOT FOR RELEASE: this commit has no public key in packaging/arch/keyring."
fi
