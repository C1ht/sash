#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# For arch.py: a disc with a folder of finished packages; two more sets of the same commit
# with a throwaway key in sash-keyring, as it is and under the next version, to install and
# update from (built now, never given to anyone); this checkout's HEAD, and the programs as
# tools/install-sash.sh would have built them.
# Usage: tools/vm/arch-iso.sh PACKAGES OUT   (writes OUT/arch.iso; keeps OUT/first, OUT/next)
set -euo pipefail
cd "$(dirname "$0")/../.."
packages=$(realpath "$1")
mkdir -p "$2"
out=$(realpath "$2")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
commit=$(cat "$packages/COMMIT")
version=$(git show "$commit:Cargo.toml" | sed -n 's/^version = "\(.*\)"/\1/p' | head -1)
next=${version%.*}.$((${version##*.} + 1))

# The same tree with only the version changed, in no branch.
export GIT_INDEX_FILE=$work/index
git read-tree "$commit"
change() { # the file, a sed script
    git show "$commit:$1" | sed "$2" > "$work/file"
    git update-index --cacheinfo "100644,$(git hash-object -w "$work/file"),$1"
}
change Cargo.toml "s/^version = \"$version\"/version = \"$next\"/"
change Cargo.lock "/^name = \"sash-/{n;s/\"$version\"/\"$next\"/}"
change packaging/arch/PKGBUILD "s/^pkgver=$version\$/pkgver=$next/"
tree=$(git write-tree)
unset GIT_INDEX_FILE
export SASH_THROWAWAY_KEY=1
if [ "$(cat "$out/next.tree" 2> /dev/null)" != "$tree" ]; then
    rm -rf -- "${out:?}/first" "${out:?}/next"
    tools/build-packages.sh "$out/first" "$commit"
    second=$(GIT_COMMITTER_NAME="The Sash Authors" GIT_COMMITTER_EMAIL=nobody@localhost \
        GIT_AUTHOR_NAME="The Sash Authors" GIT_AUTHOR_EMAIL=nobody@localhost \
        git commit-tree "$tree" -p "$commit" -m "$next, to try an update")
    tools/build-packages.sh "$out/next" "$second"
    echo "$tree" > "$out/next.tree"
fi

mkdir -p "$work"/disc/{own,first,next,tree/target/release}
cp "$packages"/*.pkg.tar.zst "$work/disc/own"
for set in first next; do cp "$out/$set"/*.pkg.tar.zst "$work/disc/$set"; done
git archive HEAD | tar -x -C "$work/disc/tree"
for package in "$packages"/*.pkg.tar.zst; do
    bsdtar -xf "$package" -C "$work/disc/tree/target/release" --strip-components=2 \
        --include 'usr/bin/sash-*' 2> /dev/null || true
done
# Arch's packages the containers have downloaded already; the guest checks their signatures.
cache=${SASH_PACKAGES_CACHE:-$HOME/.cache/sash/arch-packages}/pkg
mkdir -p "$cache"
xorriso -as mkisofs -quiet -m "download-*" -R -J -joliet-long -V SASH -o "$out/arch.iso" \
    -graft-points "/=$work/disc" "/cache=$cache"
echo "wrote $out/arch.iso ($version, then $next)"
