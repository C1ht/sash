#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Run by tools/check-packages.sh as root of a throwaway container, never on a computer:
# installs the packages in /packages, looks at them, and removes them again. With "tester":
# on Arch as it comes, with the command a person types, from a repository in a folder.
set -uo pipefail
[ -d /packages ] && [ -n "${container:-}" ] || { echo "only for the container" >&2; exit 1; }
failed=0
# Settings > Updates looks with them; pacman-contrib's timer that empties the cache stays off.
updates() {
    pacman -Qq pacman-contrib fakeroot > /dev/null || fail "Settings > Updates has not what it needs"
    [ -z "$(find /etc/systemd -name 'paccache*')" ] || fail "paccache.timer was switched on"
}
fail() { echo "FAIL: $*"; failed=1; }
state() { find /etc /usr /var/lib -path /var/lib/pacman -prune -o -name '*sash*' -print | sort
          find /etc/systemd -type l | sort; }

pacman-key --init > /dev/null 2>&1
if [ "${1:-}" = tester ]; then
    pacman-key --populate > /dev/null 2>&1
    echo "Server = https://archive.archlinux.org/repos/$SNAPSHOT/\$repo/os/\$arch" > /etc/pacman.d/mirrorlist
    pacman -Syyuu --noconfirm --disable-sandbox > /dev/null
    before=$(state)
    mkdir /repo && cp /packages/*.pkg.tar.zst /repo && repo-add -q /repo/sash.db.tar.gz /repo/*.zst
    # Unsigned until the key exists (step 4 of the plan); this container only.
    printf '[sash]\nSigLevel = Optional TrustAll\nServer = file:///repo\n' >> /etc/pacman.conf
    # docs/try-sash.md; a set built without the owner's key has no sash-keyring.
    wanted=(sash-desktop oo7)
    [ ! -e /repo/sash-keyring-[0-9]*.zst ] || wanted+=(sash-keyring)
    pacman -Syu --noconfirm --disable-sandbox "${wanted[@]}" > /tmp/install.log 2>&1 ||
        { tail -30 /tmp/install.log; fail "pacman -Syu ${wanted[*]}"; exit 1; }
    grep -E '^Total' /tmp/install.log
    pacman -Qq | grep -E '^(sash|oo7|keepassxc|kwallet|gnome-keyring|pipewire)' | paste -sd' '
    updates
    ! pacman -Qq sash-dm gnome-keyring keepassxc kwallet 2> /dev/null | grep . || fail "more than was asked for"
    for program in /usr/bin/sash-*; do
        ldd "$program" | grep 'not found' && fail "$program: a library is missing"
    done
    # It ends with an error here, and should.
    said=$(start-sash 2>&1)
    grep -q "not a text console" <<< "$said" || fail "start-sash says: $said"
    pacman -Rns --noconfirm "${wanted[@]}" > /tmp/remove.log 2>&1 || fail "removing"
    pacman -Qq | grep '^sash' && fail "still installed"
    echo "== left after removing"
    diff <(echo "$before") <(state) | grep '^[<>]'
    [ "$failed" = 0 ] && echo "ok: the command a person types, and removing it"
    exit "$failed"
fi
before=$(state)
pacman -Sy --noconfirm --disable-sandbox > /dev/null
mapfile -t packages < <(pacman -Qqp /packages/*.pkg.tar.zst)
pacman -U --noconfirm --disable-sandbox /packages/*.pkg.tar.zst > /tmp/install.log 2>&1 ||
    { tail -30 /tmp/install.log; fail "the packages do not install"; exit 1; }
sed -n "/Sash's login screen is installed/,+2p" /tmp/install.log
pacman -Qkk "${packages[@]}" | grep -v ' 0 altered files' && fail "files differ from the package"
[ ! -e /etc/systemd/system/display-manager.service ] || fail "a login screen was switched on"
[ "$(find /etc/systemd -name '*sash*' | wc -l)" = 0 ] || fail "a Sash unit was switched on"
updates
if pacman -Qq sash-keyring > /dev/null 2>&1; then
    fingerprint=$(cut -d: -f1 /usr/share/pacman/keyrings/sash-trusted)
    pacman-key --finger "$fingerprint" > /dev/null 2>&1 || fail "pacman does not know Sash's key"
fi
getent passwd sash-dm > /dev/null || fail "no user sash-dm"
[ "$(stat -c %a /var/lib/sash/greeter)" = 1777 ] || fail "/var/lib/sash/greeter"

# The names a package depends on, its own and those of sash-core, with what stands behind a
# library name (libpam.so) looked up.
depends() { # the package, which field
    local one
    for one in $(pacman -Qi "$1" "sash-core" | sed -n "/^Depends On/,/^Required By/p" |
        sed 's/^[A-Z][A-Za-z ]*: //; s/^ *//; s/: .*//' | tr ' ' '\n' | grep .); do
        pacman -Qq "$one" 2> /dev/null || echo "${one%%[=<>]*}"
    done | sort -u
}
# Libraries only a Sash window inside another desktop opens, by itself, when they are there.
nested='libX11|libXcursor|libXi|libXrandr|libxcb|libX11-xcb|libxkbcommon-x11|libwayland-egl'
pacman -Fy --disable-sandbox > /dev/null 2>&1
for package in "${packages[@]}"; do
    { depends "$package"; echo "$package"; } > /tmp/depends
    for program in $(pacman -Qlq "$package" | grep '^/usr/bin/sash'); do
        ldd "$program" | grep 'not found' && fail "$program: a library is missing"
        for library in $(readelf -d "$program" | sed -n 's/.*(NEEDED).*\[\(.*\)\]/\1/p') \
            $(strings "$program" | grep -oE 'lib[A-Za-z0-9_-]+\.so(\.[0-9]+)*' | sort -u); do
            [[ $library =~ ^($nested)\.so ]] && continue
            owner=$(pacman -Qqo "/usr/lib/$library" 2> /dev/null) ||
                { echo "note: $program names $library, which is not installed"; continue; }
            grep -qx "$owner" /tmp/depends || fail "$program loads $library: no dependency on $owner"
        done
    done
    # Programs its code starts by their full path (made by tools/check-packages.sh).
    for path in $(sed -n "s/^$package //p" /paths); do
        owners=$(pacman -Qqo "$path" 2> /dev/null || pacman -Fq "$path" 2> /dev/null)
        grep -qxFf <(sed 's/.*\///' <<< "$owners") /tmp/depends ||
            echo "note: $package names $path (${owners:-in no package}), not in its dependencies"
    done
done | sort -u | tee /tmp/found
grep -q '^FAIL' /tmp/found && failed=1

# As in tools/check-release.sh, on the programs that are given out.
refuses() { # the words it must say, the program and its arguments
    local words=$1 said
    shift
    said=$(runuser -u builder -- "$@" 2>&1)
    grep -qF -- "$words" <<< "$said" || fail "$* does not say: $words"
}
refuses "unknown argument --mode" /usr/bin/sash-wm --mode 1x1@1
refuses "exists in debug builds only" /usr/bin/sash-wm --greeter --exit-after 5
refuses "must be started by systemd as root" /usr/bin/sash-dm

echo "== namcap"
# It does not see what is opened or started while running, nor the loader every program has.
namcap /packages/*.pkg.tar.zst | grep -vE "may not be needed|Unused shared library.*ld-linux"

pacman -Rn --noconfirm "${packages[@]}" > /tmp/remove.log 2>&1 || fail "removing"
echo "== left after removing (pacman keeps users and what was made while running)"
diff <(echo "$before") <(state) | grep '^[<>]'
[ "$failed" = 0 ] && echo "ok: installs, runs, switches nothing on, and goes"
exit "$failed"
