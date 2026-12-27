#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# The key Sash's packages are signed with. Run by the owner only, on their own computer
# (docs/release.md); an agent never makes, sees or uses it. GnuPG itself asks for the
# passphrase, in this terminal; the script never gets it.
#
# - The main key only says which signing key is right. After the backup its secret part is
#   on the USB stick alone.
# - The signing key signs the packages. It stays here, behind the passphrase, for 2 years.
#
# Usage: tools/release-key.sh make              makes both, in a GnuPG home of their own
#        tools/release-key.sh backup FOLDER     copies them and the revocation certificate
#                                               to a USB stick
#        tools/release-key.sh main-away FOLDER  tries the copy, then takes the main key's
#                                               secret part off this computer
#        tools/release-key.sh public            puts the public key in packaging/arch/keyring
#        tools/release-key.sh renew FOLDER      the signing key for 2 more years, with the
#                                               main key from the stick
#        tools/release-key.sh fingerprint       what a tester compares
set -euo pipefail
umask 077
. "$(dirname "$0")/release-common.sh"
not_root
need gpg gpgconf git
GPG_TTY=$(tty) || GPG_TTY=
export GPG_TTY

have_key() {
    fingerprint=$([ ! -d "$KEY_HOME" ] || main_fingerprint)
    [[ $fingerprint =~ ^[0-9A-F]{40}$ ]]
}
try=
cleanup() {
    [ -z "$try" ] || { gpgconf --homedir "$try" --kill all || true; rm -rf -- "${try:?}"; }
}
trap cleanup EXIT

main_grip() { # a GnuPG home: the name of the main key's secret part, if it is there
    gpg --homedir "$1" --batch --with-colons --with-keygrip --list-secret-keys "$fingerprint" 2> /dev/null |
        awk -F: '$1 == "sec" { main = $15 != "#" } $1 == "grp" && main { print $10; main = 0 }'
}
main_off() { # takes the main key's secret part off this computer
    local grip
    grip=$(main_grip "$KEY_HOME")
    gpgconf --homedir "$KEY_HOME" --kill gpg-agent
    [[ ! $grip =~ ^[0-9A-F]{40}$ ]] || rm -f -- "${KEY_HOME:?}/private-keys-v1.d/${grip:?}.key"
    key --with-colons --list-secret-keys | awk -F: '
        $1 == "sec" { away = $15 == "#" } $1 == "ssb" { here = $15 != "#" } END { exit !(away && here) }' ||
        stop "something is wrong with the key here; the copy on the stick is whole"
}
command=${1:-}
[ "$command" = make ] || [ -z "$command" ] || have_key || stop "there is no key yet: $0 make"
case $command in
    make)
        ! have_key || stop "there is a key already: $(spaced "$fingerprint")"
        mkdir -p "$KEY_HOME"
        # In the terminal: the window GnuPG would open is refused inside Sash.
        [ -e "$KEY_HOME/gpg-agent.conf" ] ||
            echo "pinentry-program /usr/bin/pinentry-curses" > "$KEY_HOME/gpg-agent.conf"
        echo "GnuPG now asks for a new passphrase, twice. Take a long one, and one you will remember:"
        echo "nobody can help you if it is lost."
        key --quick-gen-key "Sash packages" ed25519 cert never
        have_key || stop "no key was made"
        key --quick-add-key "$fingerprint" ed25519 sign 2y
        echo "Made. The fingerprint: $(spaced "$fingerprint")"
        echo "Next: $0 backup FOLDER_OF_THE_USB_STICK" ;;
    backup)
        [ -d "${2:-}" ] || stop "which folder? For example: $0 backup /run/media/$USER/STICK"
        [ "$(stat -c %d "$2")" != "$(stat -c %d "$HOME")" ] ||
            stop "$2 is on the same disk as your home folder: use a USB stick"
        key --list-secret-keys --with-colons | grep -q '^sec:.*:+:' || key --list-secret-keys --with-colons |
            awk -F: '$1 == "sec" && $15 == "#" { exit 1 }' ||
            stop "the main key is no longer on this computer: copy the stick itself instead"
        to=$2/sash-key
        [ ! -e "$to" ] || stop "$to is there already"
        mkdir "$to.new"
        key --output "$to.new/secret-key.gpg" --export-secret-keys "$fingerprint"
        key --output "$to.new/public-key.gpg" --export "$fingerprint"
        cp "$KEY_HOME/openpgp-revocs.d/$fingerprint.rev" "$to.new/revocation.rev"
        cat > "$to.new/READ-ME.txt" <<-TEXT
			The key Sash's packages are signed with.
			Fingerprint: $(spaced "$fingerprint")
			secret-key.gpg   the main key and the signing key, behind the passphrase. Never copy
			                 it to a server, a cloud folder or a chat.
			revocation.rev   tells everybody the key is no longer good. It needs no passphrase.
			docs/release.md in Sash's repository says when to use each.
		TEXT
        sync -f "$to.new"
        mv "$to.new" "$to"
        sync -f "$to"
        echo "In $to. Do the same with a second stick and keep the two apart."
        echo "Then: $0 main-away $2" ;;
    main-away)
        from=${2:-}/sash-key
        [ -f "$from/secret-key.gpg" ] && [ -s "$from/revocation.rev" ] ||
            stop "there is no backup in ${2:-the folder}: $0 backup FOLDER"
        try=$(mktemp -d "${XDG_RUNTIME_DIR:-/tmp}/sash-key.XXXXXX")
        cp "$KEY_HOME/gpg-agent.conf" "$try/"
        gpg --homedir "$try" --quiet --batch --import "$from/secret-key.gpg"
        [ -n "$(main_grip "$try")" ] || stop "the backup does not hold the main key of $(spaced "$fingerprint")"
        echo "Trying the copy on the stick: type the passphrase once more."
        gpg --homedir "$try" --quiet --output "$try/opened" --export-secret-keys "$fingerprint" &&
            [ -s "$try/opened" ] || stop "the copy could not be opened. Nothing was changed."
        main_off
        echo "The main key is now on the stick alone. The signing key stays here."
        echo "Take the stick out. Next: $0 public" ;;
    renew)
        from=${2:-}/sash-key
        [ -f "$from/secret-key.gpg" ] || stop "there is no backup in ${2:-the folder}: put the stick in"
        key --import "$from/secret-key.gpg"
        key --quick-set-expire "$fingerprint" 2y '*'
        main_off
        echo "Renewed; the main key is on the stick alone again."
        echo "Next: $0 public, and a release: it brings the new date to everybody." ;;
    public)
        mkdir -p "$(dirname "$PUBLIC")"
        umask 022
        key --yes --export-options export-minimal --output "$PUBLIC" --export "$fingerprint"
        echo "$fingerprint:4:" > "$TRUSTED"
        chmod 644 "$PUBLIC" "$TRUSTED"
        refuse_secrets
        echo "The public key is in packaging/arch/keyring. Commit it, then build the packages."
        echo "Fingerprint: $(spaced "$fingerprint")" ;;
    fingerprint) spaced "$fingerprint" ;;
    *) sed -n '/^# Usage/,/^set/{/^set/!s/^# \{0,1\}//p}' "$0"; exit 2 ;;
esac
