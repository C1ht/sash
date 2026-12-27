#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Looks at the published package repository from outside: downloads what pacman would, and
# checks every signature against the public key in packaging/arch/keyring, and every package
# against the list. Also says when the server hands out something else than what was
# published last from this computer. Changes nothing; tools/release.sh runs it at the end.
# Usage: tools/repo-check.sh              the address in ~/.config/sash-release
#        tools/repo-check.sh --to FOLDER  a repository in a folder of this computer
set -euo pipefail
. "$(dirname "$0")/release-common.sh"
need curl gpg gpgv bsdtar
last=$KEEP/published
if [ "${1:-}" = --to ]; then
    folder=$(realpath "$2")
    address=file://$folder last=$folder/.published
else
    read_config
fi
[ -f "$PUBLIC" ] || stop "there is no public key in packaging/arch/keyring"
work=$(mktemp -d)
trap 'rm -rf -- "${work:?}"' EXIT
mkdir "$work/list"

get() { # name below the address, file
    curl -fsSL --proto '=http,https,file' --connect-timeout 15 --speed-time 30 --speed-limit 1 \
        --max-filesize 1G -o "$2" "$address/$1" || stop "$1 could not be downloaded"
}
signed() { # name: it and its signature, into $work
    get "x86_64/$1" "$work/$1"
    get "x86_64/$1.sig" "$work/$1.sig"
    signed_by "$PUBLIC" "$work/$1.sig" "$work/$1" || stop "$1: the signature is wrong"
}

signed sash.db
signed sash.files
get sash.gpg "$work/sash.gpg"
cmp -s "$work/sash.gpg" "$PUBLIC" || stop "sash.gpg on the server is not our public key"

bsdtar -xf "$work/sash.db" -C "$work/list"
count=0 version=
for desc in "$work"/list/*/desc; do
    field() { awk -v name="%$1%" '$0 == name { getline; print; exit }' "$desc"; }
    name=$(field FILENAME) version=$(field VERSION)
    [[ $name =~ ^[a-z0-9][a-z0-9._+-]*\.pkg\.tar\.zst$ ]] || stop "the list names a strange file"
    signed "$name"
    [ "$(sha256sum < "$work/$name")" = "$(field SHA256SUM)  -" ] || stop "$name is not the file in the list"
    rm -f -- "${work:?}/${name:?}"
    count=$((count + 1))
done
[ "$count" -gt 0 ] || stop "the list is empty"
if [ -f "$last" ] && [ "$(cat "$last")" != "$(sha256sum < "$work/sash.db")" ]; then
    stop "everything is signed, but this is not what was published last (it has version $version)"
fi
echo "ok: $count packages, version $version, downloaded from outside, every signature right"
