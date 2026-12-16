#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Builds the release binaries from this checkout and installs them where a display
# manager's Sash session runs them (ly, greetd, GDM, SDDM: /usr/share/wayland-sessions/
# sash.desktop starts /usr/bin/sash-wm). Run it after pulling or building something new;
# the next login picks it up.
#
# - Builds as you (never as root), then asks for sudo once to install.
# - Release binaries trust only root-owned programs in /usr/bin (docs/trust.md), so the
#   install is what makes a new build the one the session uses.
# - Installs: every sash binary, the session file, and the desktop portal's backend
#   files (Settings, Lockdown, Screenshot and Access, served by sash-shell).
# - Removes the stray /usr/bin/sash-*.d files an older install command copied by a glob
#   (cargo's dependency lists, not programs).
# - Where ananicy-cpp is used, installs data/ananicy/sash.rules so the session does not
#   inherit the display manager's low priority.
# - Never enables, disables or restarts a login service.
#
# Usage: tools/install-sash.sh          build and install
#        tools/install-sash.sh --check  only show what is installed and how old it is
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

if [ "${1:-}" = "--check" ]; then
    echo "Installed in /usr/bin:"
    show
    exit 0
fi

if [ "$(id -u)" = 0 ]; then
    echo "Run this as yourself, not as root: it builds as you and asks for sudo itself." >&2
    exit 1
fi

echo "== building the release binaries in $root (this checkout: $(git describe --always --dirty 2>/dev/null || echo unknown))"
cargo build --release --workspace --bins

for b in "${bins[@]}"; do
    [ -x "target/release/$b" ] || { echo "target/release/$b is missing" >&2; exit 1; }
done

echo "== installing (sudo asks for your password once)"
sudo install -o root -g root -m 0755 "${bins[@]/#/target/release/}" /usr/bin/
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
echo "Log out and pick Sash in your display manager to use this build."
if [ ! -x /usr/bin/Xwayland ]; then
    echo "Note: /usr/bin/Xwayland is missing, so X11 apps will not open (pacman -S xorg-xwayland)."
fi
