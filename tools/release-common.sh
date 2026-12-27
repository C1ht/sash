# shellcheck shell=bash
# SPDX-License-Identifier: Apache-2.0
#
# Shared by tools/release.sh, tools/release-key.sh and tools/repo-check.sh: sourced, never
# run. The owner runs those three; an agent only in tests, with throwaway keys.

ROOT=$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)
CONFIG=$HOME/.config/sash-release
# The key's own GnuPG home, the signed releases, and what was published last.
KEEP=$HOME/.local/share/sash-release
KEY_HOME=$KEEP/gnupg
PUBLIC=$ROOT/packaging/arch/keyring/sash.gpg
TRUSTED=$ROOT/packaging/arch/keyring/sash-trusted

# Never ends without a word.
trap 'echo "${0##*/}: stopped by an error at line $LINENO" >&2' ERR

stop() {
    echo "${0##*/}: $*" >&2
    exit 1
}

need() {
    local program
    for program; do
        command -v "$program" > /dev/null || stop "$program is not installed"
    done
}

not_root() {
    [ "$(id -u)" != 0 ] || stop "run this as yourself, not as root"
}

# address, upload, upload_port and upload_key, from a file of the owner's alone. It is read,
# never run as a script.
read_config() {
    local line name value
    address='' upload='' upload_port=22 upload_key=''
    [ -f "$CONFIG" ] || stop "$CONFIG is missing (docs/release.md, part 3)"
    [ "$(stat -Lc '%a %u' "$CONFIG")" = "600 $(id -u)" ] ||
        stop "$CONFIG must be yours and readable by you only: chmod 600 $CONFIG"
    while IFS= read -r line || [ -n "$line" ]; do
        [[ $line =~ ^[[:space:]]*(#.*)?$ ]] && continue
        [[ $line =~ ^([a-z_]+)=([^[:space:]]+)$ ]] || stop "$CONFIG: write each line as name=value"
        name=${BASH_REMATCH[1]} value=${BASH_REMATCH[2]}
        case $name in
            address) address=${value%/} ;;
            upload) upload=$value ;;
            upload_port) upload_port=$value ;;
            upload_key) upload_key=${value/#\~/$HOME} ;;
            *) stop "$CONFIG: $name is not a setting" ;;
        esac
    done < "$CONFIG"
    [[ $address =~ ^https?://[A-Za-z0-9][A-Za-z0-9.-]*(:[0-9]+)?(/[A-Za-z0-9._/-]+)?$ ]] ||
        stop "$CONFIG: address must look like http://IP:8090 or https://name"
    [[ $upload =~ ^[a-z_][a-z0-9_-]*@[A-Za-z0-9][A-Za-z0-9.-]*$ ]] ||
        stop "$CONFIG: upload must look like sash-upload@IP"
    [[ $upload_port =~ ^[0-9]+$ ]] || stop "$CONFIG: upload_port must be a number"
}

# What is in a file of keys. gpg wants a home folder even for that: an empty one, not the
# owner's own.
show_keys() {
    local home
    home=$(mktemp -d)
    gpg --homedir "$home" --quiet --batch --show-keys --with-colons "$1" 2> /dev/null || true
    rm -rf -- "${home:?}"
}

# Whether a text is in a file here (new ones too) or in a committed one: the first three.
written_in() { # the text, which files (git's pathspecs)
    (cd "$ROOT" && { git grep --untracked -lF -e "$1" -- "${@:2}" ||
        git grep -lF -e "$1" HEAD -- "${@:2}"; } | head -3) || true
}

# Nothing may go to GitHub that belongs on the owner's computer: the secret part of any key,
# the upload login, and the server's address (of the settings read before). Only the
# repository's README.md, which has the command to install Sash, may name the web address.
refuse_secrets() {
    local web host file found
    git -C "$ROOT" rev-parse --git-dir > /dev/null || stop "$ROOT is not a git tree"
    web=${address:-} web=${web#*://} web=${web%%[:/]*}
    for host in "$web" "${upload:+${upload#*@}}"; do
        [ -n "$host" ] || continue
        found=$(written_in "$host" . ':(exclude)README.md')
        [ -z "$found" ] || stop "the server's address is written in the repository, take it out:" "$found"
        found=$(written_in "@$host" README.md)
        [ "$host" = "$web" ] || found+=$(written_in "$host" README.md)
        [ -z "$found" ] || stop "README.md names the upload server; it may only have the web address of $CONFIG"
    done
    while IFS= read -r -d '' file; do
        case $file in
            */private-keys-v1.d/* | *.rev) ;;
            *.gpg | *.pgp | *.asc | *.key)
                show_keys "$ROOT/$file" | grep -q '^\(sec\|ssb\)' || continue ;;
            *) continue ;;
        esac
        stop "the secret part of a key is in the repository, take it out: $file"
    done < <(git -C "$ROOT" ls-files -zco --exclude-standard)
    found=$(cd "$ROOT" && git grep --untracked -lE '^-----BEGIN (PGP|OPENSSH|RSA|EC) ?PRIVATE KEY' | head -3) || true
    [ -z "$found" ] || stop "the secret part of a key is in the repository, take it out:" "$found"
}

key() {
    # The passphrase window comes from GnuPG's agent, also with --batch.
    GNUPGHOME=$KEY_HOME gpg --quiet --batch "$@"
}

main_fingerprint() { # a file of public keys, or none for the owner's own key home
    if [ $# = 1 ]; then
        show_keys "$1"
    else
        key --with-colons --list-keys 2> /dev/null
    fi | awk -F: '$1 == "pub" { main = 1 } $1 == "fpr" && main { print $10; main = 0 }'
}

# In groups of four, easier to compare.
spaced() {
    sed 's/..../& /g; s/ $//' <<< "$1"
}

# A signature that is whole, made by a key of the public key file $1, not expired and not
# revoked. gpgv trusts that file and nothing else.
signed_by() { # public key, signature, file
    local said
    said=$(gpgv --homedir /nonexistent --keyring "$(realpath "$1")" --status-fd 1 "$2" "$3" 2> /dev/null) || return 1
    grep -q '^\[GNUPG:\] GOODSIG ' <<< "$said" &&
        grep -q "^\[GNUPG:\] VALIDSIG .* $(main_fingerprint "$1")\$" <<< "$said"
}
