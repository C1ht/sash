#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Checks finished Arch packages (tools/build-packages.sh), as they would be given out:
# 1. Read only, here: every file tools/install-sash.sh installs is in exactly one package
#    with the same content and mode, or on the list below with a reason, and nothing else is
#    packaged; owners, modes and versions; no debug or test text, no path or name of this
#    computer and no private key; licences; what the install scripts may do.
# 2. In a throwaway container (packaging/arch/try-install.sh): installs everything, checks
#    that what the programs load and start comes from their dependencies, that nothing was
#    switched on, and that removing leaves nothing. Then once more on Arch as it comes, with
#    the command a person types. Skipped with --files-only.
# When all of it passes it says so in DIR/CHECKED, which tools/release.sh asks for.
# Usage: tools/check-packages.sh DIR [--files-only]
#        tools/check-packages.sh --compare DIR DIR   (two builds of the same commit)
set -euo pipefail
cd "$(dirname "$0")/.."

if [ "${1:-}" = --compare ]; then
    exec python3 -I packaging/arch/packages.py compare "$2" "$3"
fi
dir=$(realpath "$1")
rm -f -- "${dir:?}/CHECKED"
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT

# What install-sash.sh installs: the script itself, run on a copy of the tree with a cargo
# that builds nothing and a sudo that only writes down what it was asked.
mkdir -p "$work/stubs" "$work/tree"
commit=$(cat "$dir/COMMIT")
git archive "$commit" | tar -x -C "$work/tree"
printf '#!/bin/sh\nexit 0\n' > "$work/stubs/cargo"
printf '#!/bin/sh\nfor a; do printf "%%s\\t" "$a"; done >> "$SASH_ASKED"\necho >> "$SASH_ASKED"\n' \
    > "$work/stubs/sudo"
# Also where Sash is installed from packages, which the script refuses to write over.
printf '#!/bin/sh\nexit 1\n' > "$work/stubs/pacman"
chmod +x "$work/stubs/"*
mkdir -p "$work/tree/target/release"
for program in $(sed -n '/^bins=(/,/)/p' tools/install-sash.sh | grep -o 'sash-[a-z-]*'); do
    echo "stand-in for $program" > "$work/tree/target/release/$program"
    chmod +x "$work/tree/target/release/$program"
done
SASH_ASKED=$work/asked PATH="$work/stubs:$PATH" bash "$work/tree/tools/install-sash.sh" > /dev/null

# The debug-only and test-only text tools/check-release.sh looks for in sash-wm.
eval "$(sed -n '/^markers=(/,/^)/p' tools/check-release.sh)"
printf '%s\n' "${markers[@]}" > "$work/markers"
python3 -I packaging/arch/packages.py check "$dir" "$work/tree" "$work/asked" "$work/markers"

# The programs and libraries each package's code names by full path.
git grep -oE '"/usr/(bin|lib)/[A-Za-z0-9._/-]+' "$commit" -- 'sash-*/src/*.rs' ':!*test*' |
    sed -E 's/^[^:]*:(sash-[a-z-]*)[^"]*"(.*)/\1 \2/; s/^sash-(wm|shell|settings|files|ui|text|theme) /sash-core /' |
    sort -u > "$work/paths"

if [ "${2:-}" = --files-only ]; then
    echo "SKIPPED: the install in a container (--files-only)"
    exit 0
fi
CACHE=${SASH_PACKAGES_CACHE:-$HOME/.cache/sash/arch-packages}
mkdir -p "$CACHE/pkg"
in_container() { # the image, what try-install.sh gets
    nice -n 19 ionice -c 3 podman --root "$CACHE/storage" \
        --runroot "${XDG_RUNTIME_DIR:-/tmp}/sash-arch" run --rm --user root --hostname sash-try \
        -v "$dir:/packages:ro" -v "$PWD/packaging/arch/try-install.sh:/try-install.sh:ro" \
        -v "$work/paths:/paths:ro" -v "$CACHE/pkg:/var/cache/pacman/pkg" \
        -e SNAPSHOT="$(sed -n 's/^ARG SNAPSHOT=//p' packaging/arch/Containerfile)" \
        "$1" bash /try-install.sh "${@:2}"
}
in_container sash-arch-build
echo "== as a person installs it, on Arch as it comes"
in_container "$(sed -n 's/^FROM //p' packaging/arch/Containerfile)" tester
sha256sum < "$dir/SHA256SUMS" > "$dir/CHECKED"
