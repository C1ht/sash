#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Signs finished packages and publishes them. Run by the owner only (docs/release.md): it
# asks for the signing key's passphrase and uses the owner's own ssh.
#
# 1. Checks: the packages passed tools/check-packages.sh, hold the right public key, have
#    one version, newer than what is published. No server address or secret key in the tree.
# 2. Signs each package and the list of packages, in ~/.local/share/sash-release/releases.
# 3. Shows what will be published and asks once.
# 4. Uploads the packages; downloads them again through the web address; only then the list,
#    by renaming it over the old one. Until that moment nobody sees anything new.
# 5. Downloads everything as pacman would (tools/repo-check.sh), then removes what is older
#    than the last 5 versions.
# Stop it whenever you like and run the same command again: it goes on where it was.
#
# Usage: tools/release.sh PACKAGES              publishes on the server (~/.config/sash-release)
#        tools/release.sh --to FOLDER PACKAGES  the same into a folder, with no server
#        tools/release.sh --tester              the page for a tester (docs/try-sash.md) with
#                                               the address and the fingerprint filled in
#        tools/release.sh --installer           tools/get-sash.sh with the address filled in, to
#                                               send as a file (never put it on the server)
set -euo pipefail
. "$(dirname "$0")/release-common.sh"
KEEP_VERSIONS=5
not_root
need git gpg gpgv bsdtar repo-add vercmp curl

folder=
case ${1:-} in
    --tester)
        read_config
        [ -f "$PUBLIC" ] || stop "there is no public key in packaging/arch/keyring"
        fingerprint=$(main_fingerprint "$PUBLIC")
        sed -e '/^<!--/d' -e "s|ADDRESS|$address|g" -e "s|FINGERPRINT|$fingerprint|g" \
            -e "s|FINGER PRINT|$(spaced "$fingerprint")|g" "$ROOT/docs/try-sash.md"
        exit ;;
    --installer)
        read_config
        "$ROOT/tools/check-installer.sh" >&2
        sed "s|^ADDRESS=''\$|ADDRESS=$address|" "$ROOT/tools/get-sash.sh"
        exit ;;
    --to)
        [ -d "${2:-}" ] || stop "$0 --to FOLDER PACKAGES: the folder must be there"
        folder=$(realpath "$2")
        shift 2 ;;
esac
[ $# = 1 ] && [ -d "$1" ] || { sed -n '/^# Usage/,/^set/{/^set/!s/^# \{0,1\}//p}' "$0"; exit 2; }
packages=$(realpath "$1")

umask 022
work=$(mktemp -d "${XDG_RUNTIME_DIR:-/tmp}/sash-release.XXXXXX")
master=
cleanup() {
    [ -z "$master" ] || ssh -o ControlPath="$work/ssh" -O exit "$upload" 2> /dev/null || true
    rm -rf -- "${work:?}"
}
trap cleanup EXIT

# ---- The two places a release goes to: the server (sftp) or a folder.
connect() {
    if [ -n "$folder" ]; then
        last=$folder/.published
        return
    fi
    need ssh sftp setsid
    read_config
    last=$KEEP/published
    local options=(-o ControlMaster=yes -o ControlPath="$work/ssh" -o ServerAliveInterval=15 -p "$upload_port")
    [ -z "$upload_key" ] || options+=(-o IdentitiesOnly=yes -i "$upload_key")
    # One connection, so ssh asks at most once.
    ssh "${options[@]}" -fN "$upload" || stop "no connection to the server"
    master=1
}
batch() { # sftp's commands on standard input; ends at the first that fails
    # Ctrl+C reaches this script, not sftp in the middle of a command.
    setsid --wait sftp -q -o ControlPath="$work/ssh" -b - "$upload"
}
listing() { # "size name" of each file of the repository
    if [ -n "$folder" ]; then
        mkdir -p "$folder/x86_64"
        find "$folder/x86_64" -maxdepth 1 -type f -printf '%s %f\n'
    else
        batch <<< $'-mkdir x86_64\nls -lan x86_64' > "$work/said" 2> "$work/errors" ||
            { cat "$work/errors" >&2; stop "the server's folder cannot be read"; }
        awk '/^-/ { sub(".*/", "", $9); print $5, $9 }' "$work/said"
    fi
}
fetch() { # name, file
    if [ -n "$folder" ]; then
        cp "$folder/$1" "$2"
    else
        batch <<< "get \"$1\" \"$2\"" > /dev/null
    fi
}
put() { # file, folder ("" or "x86_64/"), name: under another name first, so nobody gets half
    if [ -n "$folder" ]; then
        cp "$1" "$folder/$2.upload-$3"
        mv -T "$folder/$2.upload-$3" "$folder/$2$3"
    else
        batch <<< "put \"$1\" \"$2.upload-$3\""$'\n'"rename \"$2.upload-$3\" \"$2$3\"" > /dev/null
    fi
}
remove() { # names in the repository
    local name
    if [ -n "$folder" ]; then
        for name; do rm -f -- "${folder:?}/x86_64/${name:?}"; done
    else
        for name; do echo "rm \"x86_64/${name:?}\""; done | batch > /dev/null
    fi
}

# ---- 1. The packages.
connect
refuse_secrets
[ -f "$PUBLIC" ] && [ -f "$TRUSTED" ] || stop "there is no public key yet: tools/release-key.sh public"
"$ROOT/tools/check-installer.sh" > /dev/null || stop "testers would refuse this key"
fingerprint=$(main_fingerprint "$PUBLIC")
[ -d "$KEY_HOME" ] && [ "$(main_fingerprint)" = "$fingerprint" ] ||
    stop "the key in packaging/arch/keyring is not the one on this computer"
key --with-colons --list-secret-keys "$fingerprint" | awk -F: '
    $1 == "ssb" { good = $2 !~ /[er]/ && $12 ~ /s/ && $15 != "#"; ends = $7 }
    $1 == "fpr" && good { print $10, ends; exit }' > "$work/signer"
read -r signer expires < "$work/signer" || stop "there is no good signing key on this computer"
[ -z "$expires" ] || [ $((expires - $(date +%s))) -gt $((60 * 86400)) ] ||
    echo "NOTE: the signing key ends on $(date -d "@$expires" +%F). Renew it now (docs/release.md, part 7)."

cd "$packages"
[ -f SHA256SUMS ] && [ -f COMMIT ] && sha256sum --quiet -c SHA256SUMS > /dev/null ||
    stop "$packages: the files are not those that were built"
[ "$(cat CHECKED 2> /dev/null)" = "$(sha256sum < SHA256SUMS)" ] ||
    stop "these packages have not passed tools/check-packages.sh"
shopt -s nullglob
files=(*.pkg.tar.zst)
[ "${#files[@]}" = "$(wc -l < SHA256SUMS)" ] || stop "$packages: SHA256SUMS does not name every package"
version='' names=' ' keyring=''
for file in "${files[@]}"; do
    bsdtar -xOqf "$file" .PKGINFO > "$work/info" || stop "$file is not a package"
    name=$(sed -n 's/^pkgname = //p' "$work/info")
    this=$(sed -n 's/^pkgver = //p' "$work/info")
    arch=$(sed -n 's/^arch = //p' "$work/info")
    # No epoch either: it would put a ":" in the file name.
    [[ $file =~ ^[a-z0-9][a-z0-9._-]*$ ]] && [ "$file" = "$name-$this-$arch.pkg.tar.zst" ] ||
        stop "$file: the name does not fit what is in it"
    [ "${version:=$this}" = "$this" ] || stop "$file is version $this, the others are $version"
    names+="$name "
    [ "$name" != sash-keyring ] || keyring=$file
done
for name in sash-core sash-desktop sash-keyring; do
    [[ $names == *" $name "* ]] || stop "$name is missing"
done
bsdtar -xOqf "$keyring" usr/share/pacman/keyrings/sash.gpg > "$work/packed.gpg" &&
    cmp -s "$work/packed.gpg" "$PUBLIC" ||
    stop "sash-keyring holds another key than packaging/arch/keyring: commit the key, then build again"

# ---- What is there now.
listing > "$work/there"
size_there() { awk -v name="$1" '$2 == name { print $1 }' "$work/there"; }
now='' same=''
if [ -n "$(size_there sash.db)" ]; then
    fetch x86_64/sash.db "$work/now.db"
    mkdir "$work/now"
    bsdtar -xf "$work/now.db" -C "$work/now"
    now=$(awk '$0 == "%VERSION%" { getline; print; exit }' "$work"/now/sash-core-[0-9]*/desc)
    awk '$0 == "%FILENAME%" { getline; file = $0 } $0 == "%SHA256SUM%" { getline; print $0 "  " file }' \
        "$work"/now/*/desc | sort > "$work/now.sums"
    case $(vercmp "$version" "$now") in
        -*) stop "$now is published. A lower number reaches nobody: give the older code a higher one" ;;
        0)
            sort SHA256SUMS | cmp -s - "$work/now.sums" ||
                stop "$version is published with other files. A change needs a new number"
            same=1 ;;
    esac
fi

# ---- 2. Signing.
signed=$KEEP/releases/$version
if [ -f "$signed/SHA256SUMS" ] && ! cmp -s "$signed/SHA256SUMS" SHA256SUMS; then
    # Built again since. Never published (checked above), only signed here.
    rm -rf -- "${KEEP:?}/releases/${version:?}"
fi
mkdir -p "$signed"
cp SHA256SUMS "$signed/"
GPG_TTY=$(tty) || GPG_TTY=
export GPG_TTY
sign() { # name, in $signed; what is signed already stays as it is
    ! signed_by "$PUBLIC" "$signed/$1.sig" "$signed/$1" || return 0
    key --yes --local-user "$signer!" --no-armor --output "$signed/$1.sig" --detach-sign "$signed/$1" &&
        signed_by "$PUBLIC" "$signed/$1.sig" "$signed/$1" || stop "$1 could not be signed"
}
echo "Signing Sash $version. GnuPG asks for the passphrase if it needs it."
for file in "${files[@]}"; do
    cmp -s "$file" "$signed/$file" || cp "$file" "$signed/$file"
    sign "$file"
done
if ! signed_by "$PUBLIC" "$signed/sash.db.sig" "$signed/sash.db" ||
    ! signed_by "$PUBLIC" "$signed/sash.files.sig" "$signed/sash.files"; then
    if [ -n "$same" ]; then
        # What is published stays what it is.
        fetch x86_64/sash.db "$signed/sash.db"
        fetch x86_64/sash.files "$signed/sash.files"
    else
        mkdir "$work/list"
        (cd "$signed" && repo-add --quiet "$work/list/sash.db.tar.zst" "${files[@]}") > "$work/said" 2>&1 ||
            { cat "$work/said" >&2; stop "the list could not be made"; }
        cp "$work/list/sash.db.tar.zst" "$signed/sash.db"
        cp "$work/list/sash.files.tar.zst" "$signed/sash.files"
    fi
    sign sash.db
    sign sash.files
fi

# ---- 3. What will happen.
# "version name" of each package file on the server.
while read -r _ name; do
    if [[ $name =~ -([0-9][a-z0-9._]*-[0-9.]+)-(x86_64|any)\.pkg\.tar\.zst(\.sig)?$ ]]; then
        echo "${BASH_REMATCH[1]} $name"
    fi
done < "$work/there" > "$work/versions"
{ cut -d' ' -f1 "$work/versions"; echo "$version"; } | sort -u > "$work/all"
kept=' ' old=()
while read -r one; do
    newer=0
    while read -r other; do
        [ "$(vercmp "$other" "$one")" -le 0 ] || newer=$((newer + 1))
    done < "$work/all"
    [ "$newer" -ge "$KEEP_VERSIONS" ] || kept+="$one "
done < "$work/all"
while read -r one name; do
    [[ $kept == *" $one "* ]] || old+=("$name")
done < "$work/versions"

echo
echo "To:       ${folder:-$address (through $upload)}"
echo "Now:      ${now:-nothing published}"
echo "New:      $version, from commit $(cut -c1-8 COMMIT)"
for file in "${files[@]}"; do
    printf '  %-58s %6s\n' "$file" "$(numfmt --to=iec "$(stat -c %s "$file")")"
done
if [ -n "$now" ]; then
    sed -E "s/^[^ ]+  //; s/-$now-[a-z0-9_]+\.pkg\.tar\.zst$//" "$work/now.sums" | while read -r name; do
        [[ $names == *" $name "* ]] || echo "  NOT in this release any more: $name"
    done
fi
echo "Kept:    $kept"
[ "${#old[@]}" = 0 ] || echo "Removed at the end: ${#old[@]} files of older versions"
echo "Key:      $(spaced "$fingerprint")"
echo
read -r -p "Publish this? Type yes: " answer || answer=''
[ "$answer" = yes ] || { echo "Nothing was published. Run it again when you are ready."; exit 1; }

# ---- 4. The packages, then the list.
mapfile -t leftover < <(awk '$2 ~ /^\.upload-/ { print $2 }' "$work/there")
[ "${#leftover[@]}" = 0 ] || remove "${leftover[@]}"
is_there() { # name: whether the server has exactly this file
    [ "$(size_there "$1")" = "$(stat -c %s "$signed/$1")" ] || return 1
    fetch "x86_64/$1" "$work/compare" && cmp -s "$work/compare" "$signed/$1"
}
unfinished="the upload stopped. Nothing new is visible yet; run the same command again"
for file in "${files[@]}"; do
    for one in "$file" "$file.sig"; do
        if is_there "$one"; then
            echo "  there      $one"
        else
            echo "  uploading  $one"
            put "$signed/$one" x86_64/ "$one" || stop "$unfinished"
        fi
    done
done
put "$PUBLIC" "" sash.gpg || stop "$unfinished"
web=${address:-file://$folder}
for file in "${files[@]}"; do
    for one in "$file" "$file.sig"; do
        curl -fsSL --connect-timeout 15 --speed-time 30 --speed-limit 1 -o "$work/compare" "$web/x86_64/$one" &&
            cmp -s "$work/compare" "$signed/$one" ||
            stop "$one does not come back from $web as it was uploaded. Nothing new is visible yet"
    done
done
echo "  the list"
# Four renames right after each other, and Ctrl+C waits until they are done: half of them
# would leave a list and a signature that do not fit.
trap '' INT TERM HUP
lists=(sash.files.sig sash.files sash.db.sig sash.db)
if [ -n "$folder" ]; then
    for one in "${lists[@]}"; do cp "$signed/$one" "$folder/x86_64/.upload-$one"; done
    for one in "${lists[@]}"; do mv -T "$folder/x86_64/.upload-$one" "$folder/x86_64/$one"; done
else
    {
        for one in "${lists[@]}"; do echo "put \"$signed/$one\" \"x86_64/.upload-$one\""; done
        for one in "${lists[@]}"; do echo "rename \"x86_64/.upload-$one\" \"x86_64/$one\""; done
    } | batch > /dev/null ||
        stop "the list may be half there. RUN THE SAME COMMAND AGAIN NOW: until then updates may fail for everybody"
fi
sha256sum < "$signed/sash.db" > "$last"
trap - INT TERM HUP

# ---- 5. From outside, then what is too old.
if [ -n "$folder" ]; then
    "$ROOT/tools/repo-check.sh" --to "$folder"
else
    "$ROOT/tools/repo-check.sh"
fi || stop "published, but the check from outside failed. Nothing older was removed"
[ "${#old[@]}" = 0 ] || remove "${old[@]}"
for one in "$KEEP/releases"/*/; do
    one=$(basename "$one")
    [[ $kept == *" $one "* ]] || rm -rf -- "${KEEP:?}/releases/${one:?}"
done
echo "Sash $version is published."
