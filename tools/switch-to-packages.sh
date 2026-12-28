#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# For a computer where tools/install-sash.sh installed Sash: hands those files over to the
# Arch packages, and back (docs/arch-packages-investigation.md, part 7). pacman refuses to
# write over files no package owns; this finds them, keeps a copy, and names each one to
# pacman. Your settings and calendars are not touched, and no login screen is switched on
# or off.
#
# Usage: tools/switch-to-packages.sh DIR             only shows what would happen
#        tools/switch-to-packages.sh --install DIR   does it (asks for sudo)
#        tools/switch-to-packages.sh --back          removes the packages again and puts
#                                                    the files from before back (sudo)
# DIR holds the packages (tools/build-packages.sh). Words after it go to pacman.
set -euo pipefail
kept=/var/cache/sash-before-packages.tar.zst
stop() { echo "switch-to-packages: $*" >&2; exit 1; }
[ "$(id -u)" != 0 ] || stop "run this as yourself; it asks for sudo itself"
command -v pacman > /dev/null || stop "this is only for Arch Linux and systems made from it"
installed() { pacman -Qq | grep -E '^sash-(desktop|core|keyring|dm|calculator|calendar|gallery|software|system-monitor|terminal|text-editor)$' || true; }

if [ "${1:-}" = --back ]; then
    shift
    mapfile -t packages < <(installed)
    [ "${#packages[@]}" -gt 0 ] || stop "no Sash package is installed"
    sudo test -f "$kept" || stop "$kept is missing; remove the packages and run tools/install-sash.sh"
    echo "Is Sash's firewall on (Settings > Privacy)? Switch it off first: the files from before may not have it."
    # Not -s: what Sash needs stays, the files from before need it too.
    sudo pacman -Rn "$@" "${packages[@]}"
    sudo tar --extract --zstd --file "$kept" --directory / --same-owner --same-permissions
    sudo systemctl daemon-reload
    echo "The files from before are back. sash-wm: from your next login."
    exit 0
fi

install=
if [ "${1:-}" = --install ]; then install=1; shift; fi
[ -d "${1:-}" ] || stop "give the folder with the packages"
dir=$(realpath "$1"); shift
[ -z "$(installed)" ] || stop "Sash is installed from packages already"

# The login screen only where it is now.
files=()
for file in "$dir"/sash-*.pkg.tar.zst; do
    case ${file##*/} in
        sash-dm-*) [ -e /usr/bin/sash-dm ] || continue ;;
    esac
    files+=("$file")
done
[ -f "${files[0]}" ] || stop "no packages in $dir"

here=() others=() allowed=()
while IFS= read -r path; do
    [ -e "/$path" ] || [ -L "/$path" ] || continue
    if owner=$(pacman -Qqo "/$path" 2> /dev/null); then
        others+=("/$path ($owner)")
        continue
    fi
    here+=("$path")
    # pacman reads patterns, with commas between them; DM Sans has both in its name.
    allowed+=(--overwrite "$(sed 's/[][*,\\]/?/g' <<< "$path")")
done < <(for file in "${files[@]}"; do bsdtar -tf "$file"; done | grep -v -e '/$' -e '^\.' | sort -u)
[ "${#others[@]}" = 0 ] || stop "another package has these files already: ${others[*]}"

echo "${#here[@]} files no package owns, which pacman would refuse to write over:"
printf '  /%s\n' "${here[@]}"
echo "Sash's files that no package takes over (they stay as they are):"
# Some folders in /etc are root's only: find says so with its exit status.
{ find /etc /usr -name '*sash*' ! -type d 2> /dev/null || true; } | while IFS= read -r path; do
    printf '%s\n' "${here[@]}" | grep -xF -- "${path#/}" > /dev/null ||
        pacman -Qqo "$path" > /dev/null 2>&1 || echo "  $path"
done
echo "Packages: ${files[*]##*/}"
if [ -z "$install" ]; then
    echo "Nothing was changed. To do it: tools/switch-to-packages.sh --install $dir"
    exit 0
fi
[ "${#here[@]}" -gt 0 ] || stop "nothing to hand over; install the packages with pacman"
printf '%s\n' "${here[@]}" |
    sudo tar --create --zstd --file "$kept" --directory / --verbatim-files-from --files-from -
echo "Copy of the files from before: $kept"
sudo pacman -U "${allowed[@]}" "$@" "${files[@]}"
echo "Done. The dock restarts by itself; sash-wm: from your next login."
echo "To go back: tools/switch-to-packages.sh --back"
