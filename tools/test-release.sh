#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Tries the whole way of a release in a throwaway container (packaging/arch/try-release.sh):
# keys made and thrown away, toy packages, a real sshd, web server and pacman. Never your
# keys, ssh, server or pacman. Needs the image of tools/build-packages.sh.
# Usage: tools/test-release.sh
set -euo pipefail
cd "$(dirname "$0")/.."
CACHE=${SASH_PACKAGES_CACHE:-$HOME/.cache/sash/arch-packages}
mkdir -p "$CACHE/pkg"
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
# What is here now, without the test itself: it names the test's addresses.
git ls-files -zco --exclude-standard packaging tools docs/try-sash.md docs/release.md LICENSE |
    grep -zvE 'try-release|test-release' | xargs -0 cp --parents -t "$work"
nice -n 19 ionice -c 3 podman --root "$CACHE/storage" \
    --runroot "${XDG_RUNTIME_DIR:-/tmp}/sash-arch" run --rm --user root --hostname sash-release \
    --add-host packages.test:127.0.0.1 --add-host moved.test:127.0.0.1 --tmpfs /stick:mode=1777 \
    -v "$work:/tree:ro" -v "$PWD/packaging/arch/try-release.sh:/try-release.sh:ro" \
    -v "$CACHE/pkg:/var/cache/pacman/pkg" sash-arch-build bash /try-release.sh
