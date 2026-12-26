#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Runs as root inside the test guest (login.py): what sash-dm needs there.
# Usage: login-guest.sh setup          packages and the two made-up people
#        login-guest.sh install DISC   the programs and files of that disc, as
#                                      tools/install-sash.sh installs them
set -e
case $1 in
setup)
    export DEBIAN_FRONTEND=noninteractive
    apt-get update -qq
    apt-get install -y -qq --no-install-recommends libpipewire-0.3-0t64 fontconfig \
        libpam-systemd dbus-user-session accountsservice > /dev/null
    for name in alice bob; do
        id "$name" > /dev/null 2>&1 || useradd -m -s /bin/bash "$name"
        echo "$name:pw$name" | chpasswd
    done
    # Left by the other scenarios: not a person who logs in here.
    ! id sash > /dev/null 2>&1 || usermod -s /usr/sbin/nologin sash
    ;;
install)
    for name in sash-wm sash-shell sash-greeter sash-dm; do
        install -o root -g root -m 0755 "$2/$name" "/usr/bin/.$name.new"
        mv -f "/usr/bin/.$name.new" "/usr/bin/$name"
    done
    data=$2/data
    install -m 0644 -D "$data/sash.desktop" /usr/share/wayland-sessions/sash.desktop
    install -m 0644 -D "$data/systemd/sash-dm.service" /usr/lib/systemd/system/sash-dm.service
    install -m 0644 -D "$data/sysusers.d/sash-dm.conf" /usr/lib/sysusers.d/sash-dm.conf
    install -m 0644 -D "$data/tmpfiles.d/sash-dm.conf" /usr/lib/tmpfiles.d/sash-dm.conf
    for service in sash-dm sash-dm-greeter; do
        install -m 0644 -D "$data/pam.d/$service" "/usr/lib/pam.d/$service"
    done
    # Not on the disc of an older commit.
    if [ -f "$data/systemd/sash-slice.conf" ]; then
        units=/usr/lib/systemd/system
        for slice in user.slice.d user-.slice.d; do
            install -m 0644 -D "$data/systemd/sash-slice.conf" "$units/$slice/50-sash.conf"
        done
        install -m 0644 -D "$data/systemd/sash-session.conf" "$units/session-.scope.d/50-sash.conf"
    fi
    systemd-sysusers /usr/lib/sysusers.d/sash-dm.conf
    systemd-tmpfiles --create /usr/lib/tmpfiles.d/sash-dm.conf
    systemctl daemon-reload
    ;;
*)
    exit 2
    ;;
esac
echo "$1 done"
