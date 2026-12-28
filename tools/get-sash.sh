#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Installs Sash on Arch Linux and what is based on it (CachyOS): trusts the key of Sash's
# packages, adds their repository and installs them with pacman. Says first what it will do,
# and asks once. Run it as yourself; it uses sudo for the steps that need it.
#
#   bash get-sash.sh ADDRESS     installs; again with another address: changes the address
#   bash get-sash.sh --remove    takes Sash, the repository and the key away again
#
# The key's fingerprint is written here and nowhere on the server, so the server cannot
# choose the key. Never put this file on the server of the packages.
set -euo pipefail

FINGERPRINT=CDA0DCC0BE5057554E23FB976C0B5668CB0447D1
# Filled in by tools/release.sh --installer.
ADDRESS=''
CONF=/etc/pacman.conf
COPY=/etc/pacman.conf.before-sash

work='' conf_changed='' key_added=''

say() { printf '%s\n' "$@"; }
stop() {
    printf '\nget-sash: %s\n' "$@" >&2
    exit 1
}
ask() {
    local answer=''
    read -r -p "$1 Type yes: " answer || true
    case ${answer,,} in y | yes) ;; *) say "" "Nothing was changed."; exit 1 ;; esac
}
installed() { pacman -Qq sash-desktop > /dev/null 2>&1; }
known_key() { sudo pacman-key --list-keys "$FINGERPRINT" > /dev/null 2>&1; }

# pacman.conf without the [sash] section (also one switched off with #), or with the one
# given, in the old one's place or at the end. Every other line stays as it is.
with_section() { # the section, or nothing
    awk -v section="$1" '
        function blanks() { while (blank > 0) { print ""; blank-- } }
        /^#?[ \t]*\[sash\][ \t]*$/ {
            if (section != "" && !done) { blanks(); print section; done = 1 }
            else if (blank > 0) blank--
            inside = 1; next
        }
        inside && /^#?[ \t]*(SigLevel|Server|CacheServer|Usage)[ \t]*=/ { next }
        { inside = 0 }
        /^[ \t]*$/ { blank++; next }
        { blanks(); print }
        END { blanks(); if (section != "" && !done) print "\n" section }' "$CONF"
}
write_conf() { # the section, or nothing
    with_section "$1" > "$work/pacman.conf"
    # As pacman reads it: the other repositories are the same.
    [ "$(pacman-conf --config "$work/pacman.conf" --repo-list | grep -vx sash)" = \
        "$(pacman-conf --repo-list | grep -vx sash)" ] || return 1
    if ! grep -qE '^#?[[:space:]]*\[sash\]' "$CONF"; then
        sudo cp -p "$CONF" "$COPY" || return 1
    fi
    sudo cp "$work/pacman.conf" "$CONF"
}

finish() {
    local status=$?
    trap - EXIT
    trap '' INT TERM HUP
    set +e
    if [ -n "$conf_changed$key_added" ] && [ "$status" != 0 ]; then
        if installed; then
            say "" "Sash is installed, but pacman did not finish. The repository stays." \
                "Try: sudo pacman -Syu" >&2
        else
            [ -z "$conf_changed" ] || write_conf '' ||
                say "The repository could not be taken out: delete the [sash] lines in $CONF." >&2
            [ -z "$key_added" ] || sudo pacman-key --delete "$FINGERPRINT" > /dev/null 2>&1
            say "" "Sash was not installed. Its repository is out of $CONF again." \
                "The reason is in the lines above; send them to whoever gave you this." \
                "Before you install anything else, run: sudo pacman -Syu" >&2
        fi
    fi
    [ -z "$work" ] || rm -rf -- "${work:?}"
    exit "$status"
}

check_computer() {
    local like program
    [ "$(id -u)" != 0 ] || stop "run this as yourself, without sudo. It asks for your password when it needs it."
    # shellcheck disable=SC1091
    like=$(. /etc/os-release 2> /dev/null && echo " ${ID:-} ${ID_LIKE:-} ") || like=''
    [[ $like == *" arch "* ]] || stop "this is not Arch Linux or based on it. Sash has packages only for that."
    [ "$(uname -m)" = x86_64 ] || stop "Sash has packages only for 64-bit Intel and AMD processors (x86_64)."
    for program in pacman pacman-key pacman-conf sudo curl gpg awk pgrep; do
        command -v "$program" > /dev/null || stop "$program is missing on this computer."
    done
    [ ! -e /var/lib/pacman/db.lck ] ||
        stop "pacman is busy: another update or installation is running. Wait until it is done, then try again."
}

# polkit asks for passwords through a helper that systemd starts with the computer: where polkit
# has just come with Sash, every password prompt fails until then. Started this once, never
# switched on.
start_password_helper() {
    local unit=polkit-agent-helper.socket
    if ! systemctl cat "$unit" > /dev/null 2>&1 || systemctl is-active --quiet "$unit"; then
        return
    fi
    say "" "Starting the system's password prompt once, so that it works without a restart:" \
        "sudo systemctl start $unit"
    sudo systemctl start "$unit" || say "" "That did not work: restart the computer once before you use Sash."
}

fetch() { curl -fsSL --proto '=http,https' --connect-timeout 15 --max-time 90 --max-filesize 5000000 -o "$2" "$1"; }

get_key() { # into $work/sash.gpg: this one key and nothing else the server may have sent
    local got
    if ! fetch "$address/sash.gpg" "$work/fetched" || ! fetch "$address/x86_64/sash.db" "$work/list"; then
        stop "the server at $address does not answer as it should. Nothing was changed. Check the address, or try later."
    fi
    mkdir -m 700 "$work/gnupg"
    # A throwaway home: your own keys are not touched.
    local mine=(gpg --homedir "$work/gnupg" --batch --quiet --no-autostart)
    "${mine[@]}" --import "$work/fetched" 2> /dev/null || true
    got=$("${mine[@]}" --with-colons --list-keys 2> /dev/null |
        awk -F: '$1 == "pub" { main = 1 } $1 == "fpr" && main { print $10; main = 0 }') || got=''
    if [ "$got" != "$FINGERPRINT" ]; then
        stop "STOP. THE SERVER'S KEY IS NOT SASH'S KEY.
  It should be: $FINGERPRINT
  The server has: ${got:-no key at all}
Nothing was changed. Do not install from there, and tell whoever gave you the address."
    fi
    "${mine[@]}" --export "$FINGERPRINT" > "$work/sash.gpg"
}

install_sash() {
    address=${1:-$ADDRESS}
    address=${address%/}
    [ -n "$address" ] || stop "the address is missing: bash get-sash.sh ADDRESS"
    [[ $address =~ ^https?://[A-Za-z0-9][A-Za-z0-9.-]*(:[0-9]+)?(/[A-Za-z0-9._/-]+)?$ ]] ||
        stop "\"$address\" is not an address. It looks like http://NUMBERS:8090"
    check_computer
    work=$(mktemp -d)
    trap finish EXIT
    trap 'exit 130' INT TERM HUP
    get_key

    # What keeps the passwords apps save: oo7, named so that pacman never asks which one.
    # Another one that is there stays, with the passwords in it.
    local packages=(sash-desktop sash-keyring) keeper
    keeper=$(LC_ALL=C pacman -Qi | awk '/^Name / { name = $3 }
        /^Provides .* org\.freedesktop\.secrets/ { print name }' | paste -sd' ')
    if pacman -T org.freedesktop.secrets > /dev/null; then
        keeper="Your saved passwords stay where they are: ${keeper:-your keyring} stays in use."
    else
        packages+=(oo7)
        keeper="oo7 is installed with it, and keeps the passwords apps save."
    fi
    say "" "The server's key is Sash's key. This will now:" "" \
        "  1. tell pacman to trust that key" \
        "  2. add Sash's repository to $CONF (a copy stays in $COPY)" \
        "  3. update your whole system, as always on Arch, and install Sash" \
        "  4. start the system's password prompt, if it does not run yet" "" \
        "$keeper" \
        "The desktop you have stays. pacman shows its list and asks before it installs. If it" \
        "wants to REMOVE something you use, answer no." ""
    ask "Go on?"

    # Also when it is known: the server's may have a later end.
    known_key || key_added=1
    sudo pacman-key --add "$work/sash.gpg"
    sudo pacman-key --lsign-key "$FINGERPRINT" > "$work/said" 2>&1 ||
        { cat "$work/said" >&2; stop "pacman could not be told to trust the key."; }
    conf_changed=1
    write_conf "[sash]
SigLevel = Required
Server = $address/x86_64" || stop "$CONF could not be changed."
    say "" "sudo pacman -Syu --needed ${packages[*]}"
    sudo pacman -Syu --needed "${packages[@]}"
    # Nothing to take back from here on.
    conf_changed='' key_added=''
    start_password_helper

    say "" "Sash is installed. Now:" "" \
        "  Start    Log out. On the login screen choose Sash in the list of sessions. Without a" \
        "           login screen: log in on a text console and type start-sash" \
        "  Update   sudo pacman -Syu, then log out and in" \
        "  Remove   from your other desktop: bash get-sash.sh --remove" "" \
        "If the kernel or the graphics driver was updated above, restart the computer first."
}

remove_sash() {
    check_computer
    local packages
    mapfile -t packages < <(pacman -Qq | grep '^sash-')
    if pgrep -x sash-wm > /dev/null; then
        stop "Sash is running. Log out of it, log in to your other desktop, and run this there."
    fi
    case $(systemctl is-enabled sash-dm 2> /dev/null) in
        enabled*) stop "Sash's login screen is switched on. Switch your old one on first, or the computer starts without one." ;;
    esac
    work=$(mktemp -d)
    trap 'rm -rf -- "${work:?}"' EXIT
    case $(systemctl is-enabled sash-firewall 2> /dev/null) in
        enabled*) stop "Sash's firewall is on. Switch it off first, in Sash's Settings > Privacy and security, or: sudo systemctl disable --now sash-firewall" ;;
    esac
    say "" "This will now:" "" \
        "  1. remove ${packages[*]:-no packages, there are none}" \
        "  2. take Sash's repository out of $CONF" \
        "  3. take Sash's key away from pacman" ""
    ask "Go on?"
    if [ "${#packages[@]}" != 0 ]; then
        sudo pacman -Rns "${packages[@]}" || stop "pacman removed nothing. The repository and the key are still there."
    fi
    write_conf '' || stop "Sash is removed, but $CONF could not be changed: delete the [sash] lines in it."
    sudo rm -f "$COPY"
    ! known_key || sudo pacman-key --delete "$FINGERPRINT" > /dev/null 2>&1 ||
        stop "Sash is removed, but its key is still there: sudo pacman-key --delete $FINGERPRINT"
    say "" "Sash is removed. Your own files stay in ~/.local/state/sash and ~/.local/share/sash" \
        "(calendars). oo7 or another keyring stays too: your passwords may be in it. If you" \
        "switched ufw or firewalld on or off in Settings, it stays as you left it."
}

main() {
    case $0 in
        bash | */bash | sh | */sh) stop "save this script and run it: pacman has questions for you." ;;
    esac
    case ${1:-} in
        --remove) remove_sash ;;
        -*) stop "use: bash get-sash.sh ADDRESS, or bash get-sash.sh --remove" ;;
        *) install_sash "${1:-}" ;;
    esac
}

# The last line, so half a download does nothing.
main "$@"
