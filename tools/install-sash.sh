#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Builds the release binaries from this checkout and installs them where a display
# manager's Sash session runs them (ly, greetd, GDM, SDDM: /usr/share/wayland-sessions/
# sash.desktop starts /usr/bin/sash-wm). Run it after pulling or building something new.
#
# What takes the new build when (owner, 2026-12-16: update apps and the shell without
# closing the session):
# - An app (Files, Gallery, Settings, ...): the next window opened. Windows already open
#   keep the version they started with until closed.
# - The shell (the dock, the launcher, the lock screen): restarts by itself about two
#   seconds after the install (it watches its program file), or once unlocked.
# - sash-wm and the login screen: the next login. The compositor holds every window, so
#   it cannot be swapped while the session runs.
#
# - Builds as you (never as root), then asks for sudo once to install.
# - Release binaries trust only root-owned programs in /usr/bin (docs/trust.md), so the
#   install is what makes a new build the one the session uses.
# - Installs only the programs that differ from what is in /usr/bin, each atomically (a
#   root-owned copy under a temporary name, then renamed over the old one), so a running
#   copy is never touched and nothing ever sees a half-written program. Also the
#   session file and the desktop portal's backend files (Settings, Lockdown, Screenshot
#   and Access, served by sash-shell).
# - Removes the stray /usr/bin/sash-*.d files an older install command copied by a glob
#   (cargo's dependency lists, not programs).
# - Where ananicy-cpp is used, installs data/ananicy/sash.rules so the session does not
#   inherit the display manager's low priority.
# - Never enables, disables or restarts a login service.
#
# Usage: tools/install-sash.sh               build and install everything that changed
#        tools/install-sash.sh gallery shell only those (names with or without sash-;
#                                            builds only their crates)
#        tools/install-sash.sh --check       only show what is installed and how old it is
set -euo pipefail

root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$root"

bins=(sash-wm sash-shell sash-greeter sash-settings sash-files sash-software
      sash-text-editor sash-gallery sash-system-monitor sash-calculator)

show() {
    for b in "${bins[@]}"; do
        if [ -e "/usr/bin/$b" ]; then
            printf '  %-22s %s\n' "$b" "$(date -r "/usr/bin/$b" '+%Y-%m-%d %H:%M')"
        else
            printf '  %-22s not installed\n' "$b"
        fi
    done
}

# Each binary's crate (sash-greeter is a second binary of sash-shell).
crate_of() {
    case "$1" in
        sash-greeter) echo sash-shell ;;
        *) echo "$1" ;;
    esac
}

if [ "${1:-}" = "--check" ]; then
    echo "Installed in /usr/bin:"
    show
    exit 0
fi

if [ "$(id -u)" = 0 ]; then
    echo "Run this as yourself, not as root: it builds as you and asks for sudo itself." >&2
    exit 1
fi

picked=()
for arg in "$@"; do
    name="sash-${arg#sash-}"
    found=
    for b in "${bins[@]}"; do [ "$b" = "$name" ] && found=1; done
    if [ -z "$found" ]; then
        echo "unknown program: $arg (one of: ${bins[*]#sash-})" >&2
        exit 1
    fi
    picked+=("$name")
done

echo "== building in $root (this checkout: $(git describe --always --dirty 2>/dev/null || echo unknown))"
if [ "${#picked[@]}" -gt 0 ]; then
    bins=("${picked[@]}")
    packages=()
    for b in "${bins[@]}"; do packages+=(-p "$(crate_of "$b")"); done
    cargo build --release "${packages[@]}" --bins
else
    cargo build --release --workspace --bins
fi

for b in "${bins[@]}"; do
    [ -x "target/release/$b" ] || { echo "target/release/$b is missing" >&2; exit 1; }
done

changed=()
for b in "${bins[@]}"; do
    cmp -s "target/release/$b" "/usr/bin/$b" || changed+=("$b")
done

echo "== installing (sudo asks for your password once)"
for b in "${changed[@]}"; do
    # Root-owned and complete under a temporary name first, then one rename: the old
    # file stays whole for whatever runs it, and the shell's watch sees one finished file.
    sudo install -o root -g root -m 0755 "target/release/$b" "/usr/bin/.$b.new"
    sudo mv -f "/usr/bin/.$b.new" "/usr/bin/$b"
done
sudo install -o root -g root -m 0644 data/sash.desktop /usr/share/wayland-sessions/sash.desktop
sudo install -o root -g root -m 0644 -D sash-shell/data/sash.portal \
    /usr/share/xdg-desktop-portal/portals/sash.portal
sudo install -o root -g root -m 0644 sash-shell/data/sash-portals.conf \
    /usr/share/xdg-desktop-portal/sash-portals.conf

# ananicy-cpp (CachyOS and others) gives a display manager such as ly a low priority
# that the session would inherit: Sash gets the rule Hyprland gets.
if [ -d /etc/ananicy.d ]; then
    sudo install -o root -g root -m 0644 data/ananicy/sash.rules /etc/ananicy.d/sash.rules
    echo "== installed /etc/ananicy.d/sash.rules (ananicy picks it up at its next start or reboot)"
fi

stray=()
for b in "${bins[@]}"; do
    [ -e "/usr/bin/$b.d" ] && stray+=("/usr/bin/$b.d")
done
if [ "${#stray[@]}" -gt 0 ]; then
    echo "== removing ${#stray[@]} stray dependency lists (/usr/bin/sash-*.d)"
    sudo rm -f -- "${stray[@]}"
fi

echo "== done. Installed:"
show
if [ "${#changed[@]}" -eq 0 ]; then
    echo "Every program was already up to date."
fi
for b in "${changed[@]}"; do
    case "$b" in
        sash-wm|sash-greeter) echo "  $b: takes effect at your next login" ;;
        sash-shell) echo "  $b: the dock restarts by itself in a few seconds (after unlocking, if locked)" ;;
        *) echo "  $b: open a new window to use it (open windows keep the old version until closed)" ;;
    esac
done
if [ ! -x /usr/bin/Xwayland ]; then
    echo "Note: /usr/bin/Xwayland is missing, so X11 apps will not open (pacman -S xorg-xwayland)."
fi
