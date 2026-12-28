#!/usr/bin/env bash
# SPDX-License-Identifier: Apache-2.0
#
# Inside a throwaway container, as root (tools/test-release.sh). The user "owner" plays the
# owner, root's pacman a tester, sshd and a small web server the server. The commands of
# docs/try-sash.md and docs/release.md are taken from those pages.
set -uo pipefail
failed=0
count=0
ok() { count=$((count + 1)); echo "ok    $1"; }
bad() { failed=1; echo "FAIL  $1"; tail -15 /tmp/said | sed 's/^/      /'; }
works() { local what=$1; shift; if "$@" > /tmp/said 2>&1 < /dev/null; then ok "$what"; else bad "$what"; fi; }
# The command must fail and say so.
refuses() { # what, words, command
    local what=$1 words=$2
    shift 2
    if "$@" > /tmp/said 2>&1 < /dev/null; then bad "$what (it went through)"
    elif grep -qaE -- "$words" /tmp/said; then ok "$what"
    else bad "$what (other words)"; fi
}
installed() { pacman -Q sash-core 2> /dev/null | cut -d' ' -f2; }
is() { if [ "$2" = "$3" ]; then ok "$1"; else echo "$2 is not $3" > /tmp/said; bad "$1"; fi; }

echo "== setting up"
sed -i 's/^#\?DisableSandbox.*//; s/^\[options\]/[options]\nDisableSandbox/' /etc/pacman.conf
pacman -Sy --noconfirm --needed git openssh sudo > /tmp/said 2>&1 || { bad "git and openssh"; exit 1; }
# The image has the keys but not the master key every installed Arch made for itself.
works "pacman-key --init, as on an installed system" pacman-key --init
useradd -m owner
files=/srv/sash-repo/files
own() { runuser -u owner -- env HOME=/home/owner PATH="/stubs:$PATH" "$@"; }
tree=/home/owner/sash
cp -r /tree $tree && chown -R owner: $tree
save() { own git -C $tree add -A && own git -C $tree -c user.name=x -c user.email=x@x commit -qm "$1"; }
own git -C $tree init -q 2> /dev/null
save start
mkdir /stubs
# Types the passphrase, as the owner would.
cat > /usr/local/bin/pinentry-test << 'P'
#!/bin/sh
echo "OK ready"
while read -r word _; do case $word in
    GETPIN) echo "D throwaway"; echo OK ;;
    BYE) echo OK; exit ;;
    *) echo OK ;;
esac; done
P
chmod +x /usr/local/bin/pinentry-test
data=/home/owner/.local/share/sash-release
own mkdir -p -m 700 $data/gnupg
echo "pinentry-program /usr/local/bin/pinentry-test" | own tee $data/gnupg/gpg-agent.conf > /dev/null

echo "== the key"
release_key() { own $tree/tools/release-key.sh "$@"; }
refuses "no key, no backup" "there is no key yet" release_key backup /stick
works "make" release_key make
refuses "a second key is refused" "there is a key already" release_key make
refuses "a backup on the same disk is refused" "same disk" release_key backup /home/owner
refuses "main-away without a backup" "there is no backup" release_key main-away /stick
works "backup" release_key backup /stick
install -m 644 /stick/sash-key/secret-key.gpg /tmp/whole.gpg
own gpg --homedir $data/gnupg --batch --export > /stick/sash-key/secret-key.gpg 2> /dev/null
refuses "main-away with a broken backup" "does not hold the main key" release_key main-away /stick
cat /tmp/whole.gpg > /stick/sash-key/secret-key.gpg
works "main-away" release_key main-away /stick
secrets() { own gpg --homedir $data/gnupg --batch --with-colons -K 2> /dev/null; }
is "the main key's secret part is gone, the signing key's is here" \
    "$(secrets | awk -F: '$1 ~ /^(sec|ssb)$/ { printf "%s%s ", $1, $15 }')" "sec# ssb+ "
refuses "a backup without the main key is refused" "no longer on this computer" release_key backup /stick
works "public" release_key public
fingerprint=$(release_key fingerprint | tr -d ' ')
is "a fingerprint" "$(grep -cE '^[0-9A-F]{40}$' <<< "$fingerprint")" 1
works "the real script has the real key's fingerprint" /tree/tools/check-installer.sh
refuses "a script with another key's is noticed" "is not that of" own $tree/tools/check-installer.sh
own sed -i "s/^FINGERPRINT=.*/FINGERPRINT=$fingerprint/" $tree/tools/get-sash.sh
works "with this key's it fits" own $tree/tools/check-installer.sh
save key

echo "== toy packages"
build() { # version, folder: as tools/build-packages.sh and check-packages.sh leave them
    local at to
    at=$(own mktemp -d /home/owner/build.XXXX) to=/home/owner/$2
    own mkdir "$to"
    own cp -r $tree/packaging/arch/keyring $tree/packaging/arch/sash-keyring.install "$at/"
    cat > "$at/PKGBUILD" << P
pkgbase=sash
pkgname=(sash-core sash-desktop sash-keyring)
pkgver=$1
pkgrel=1
arch=(x86_64)
options=(!debug)
license=(Apache-2.0)
package_sash-core() { install -d "\$pkgdir/usr/share/sash-toy"; echo "$1" > "\$pkgdir/usr/share/sash-toy/version"; head -c 300000 /dev/urandom > "\$pkgdir/usr/share/sash-toy/weight"; }
package_sash-desktop() { depends=("sash-core=$1-1" org.freedesktop.secrets); install -d "\$pkgdir/usr/share/sash-toy"; echo "$1" > "\$pkgdir/usr/share/sash-toy/desktop"; }
package_sash-keyring() { install=sash-keyring.install; install -Dm644 -t "\$pkgdir/usr/share/pacman/keyrings" "\$startdir"/keyring/sash{.gpg,-trusted}; }
P
    (cd "$at" && own env PKGDEST="$to" PKGEXT=.pkg.tar.zst makepkg -d --noconfirm) > /tmp/said 2>&1 || bad "building $1"
    own sh -c "cd $to && git -C $tree rev-parse HEAD > COMMIT
        sha256sum *.pkg.tar.zst > SHA256SUMS; sha256sum < SHA256SUMS > CHECKED"
}
publish() { # answer, arguments
    local answer=$1
    shift
    own sh -c "echo $answer | \"\$0\" \"\$@\"" $tree/tools/release.sh "$@"
}
repo_check() { own $tree/tools/repo-check.sh "$@"; }
cd /home/owner || exit 1
build 0.0.1 p1
build 0.0.2 p2

echo "== into a folder, with no server"
own mkdir folder
refuses "an answer other than yes" "Nothing was published" publish no --to /home/owner/folder p1
is "nothing is in the folder then" "$(find folder -type f | wc -l)" 0
works "publishing into a folder" publish yes --to /home/owner/folder p1
works "repo-check on the folder" repo_check --to /home/owner/folder

echo "== the server: setup.sh with a real sshd, and a stand-in for docker"
ssh-keygen -A > /dev/null
/usr/sbin/sshd
cat > /usr/local/bin/docker << 'P'
#!/bin/sh
case "$*" in --version) echo "Docker version 0" ;; "compose ps"*) echo running ;; esac
P
cat > /usr/local/bin/systemctl << 'P'
#!/bin/sh
[ "$*" = "reload ssh" ] && kill -HUP "$(cat /run/sshd.pid)" && sleep 0.5
P
chmod +x /usr/local/bin/docker /usr/local/bin/systemctl
own mkdir -m 700 .ssh
own ssh-keygen -q -t ed25519 -N '' -f .ssh/sash-upload -C sash-upload
setup() { sh /tree/packaging/server/setup.sh "$@"; }
refuses "setup.sh refuses the secret half" "not the public half" setup "$(cat .ssh/sash-upload)"
refuses "setup.sh refuses options" "not the public half" setup 'command="x" ssh-ed25519 AAAA'
works "setup.sh" setup "$(cat .ssh/sash-upload.pub)"
works "setup.sh again" setup "$(cat .ssh/sash-upload.pub)"
own sh -c 'ssh-keyscan packages.test > .ssh/known_hosts 2> /dev/null'
(cd $files && exec python3 -m http.server 8090 > /dev/null 2>&1) &
web=$!
as_upload() { own ssh -o BatchMode=yes -i .ssh/sash-upload "$@"; }
by_sftp() { echo "$1" > /tmp/batch; own sftp -b /tmp/batch -i .ssh/sash-upload sash-upload@packages.test; }
refuses "the upload account has no shell" "sftp" as_upload sash-upload@packages.test id
is "not even an answer" "$(grep -c uid= /tmp/said)" 0
refuses "it cannot write above its folder" "[Pp]ermission denied" by_sftp 'put /etc/hostname /outside'
refuses "it cannot read the server's files" "not found" by_sftp 'get /etc/passwd /tmp/stolen'
refuses "no forwarding" "forwarding failed" timeout 5 runuser -u owner -- ssh -o BatchMode=yes -i .ssh/sash-upload \
    -o UserKnownHostsFile=/home/owner/.ssh/known_hosts -o ExitOnForwardFailure=yes \
    -R 9999:127.0.0.1:22 -N sash-upload@packages.test

echo "== what release.sh refuses"
own mkdir -p .config
printf 'address=http://packages.test:8090\nupload=sash-upload@packages.test\nupload_key=~/.ssh/sash-upload\n' |
    own tee .config/sash-release > /dev/null
refuses "settings others can read" "readable by you only" publish yes p1
chmod 600 .config/sash-release
own sh -c "echo 'try packages.test' > $tree/note"
refuses "the address in a new file" "the server's address is written" publish yes p1
save oops
rm /home/owner/sash/note
refuses "the address in a committed file" "the server's address is written" publish yes p1
own git -C $tree reset -q --hard HEAD~1
in_file() { own mkdir -p "$(dirname "$tree/$1")"; own sh -c "echo '$2' >> $tree/$1"; }
in_file README.md 'bash get-sash.sh http://packages.test:8090'
refuses "the web address in README.md is fine" "Nothing was published" publish no p1
save readme
refuses "also a committed one" "Nothing was published" publish no p1
in_file docs/README.md 'http://packages.test:8090'
refuses "but not in another README.md" "the server's address is written" publish yes p1
own rm $tree/docs/README.md
in_file README.md 'sftp sash-upload@packages.test'
refuses "nor the upload login in it" "names the upload server" publish yes p1
save login
refuses "nor a committed one" "names the upload server" publish yes p1
own git -C $tree reset -q --hard HEAD~1
sed -i 's|^address=.*|address=http://moved.test:8090|' .config/sash-release
refuses "nor the upload server's name, when the web address is another" "names the upload server" publish yes p1
sed -i 's|^address=.*|address=http://packages.test:8090|' .config/sash-release
own cp /tmp/whole.gpg $tree/packaging/arch/keyring/mine.gpg
refuses "a secret key in the tree" "secret part of a key" publish yes p1
rm /home/owner/sash/packaging/arch/keyring/mine.gpg
mv p1/CHECKED p1/aside
refuses "packages that were not checked" "have not passed" publish yes p1
mv p1/aside p1/CHECKED
cp -a p1 altered
echo x >> altered/sash-core-0.0.1-1-x86_64.pkg.tar.zst
refuses "a package changed after the check" "not those that were built" publish yes altered
is "the server is still empty" "$(find $files -type f | wc -l)" 0

echo "== the first version, and the tester's page word by word"
works "publishing 0.0.1" publish yes p1
is "sash.gpg and both lists are readable" "$(stat -c %a $files/sash.gpg $files/x86_64/sash.db $files/x86_64/sash.db.sig | sort -u)" 644
own $tree/tools/release.sh --tester > /tmp/page
is "the page has no blanks left" "$(grep -cE 'ADDRESS|FINGER ?PRINT|<!--' /tmp/page)" 0
commands() { # heading, page: its commands
    awk -v part="## $1" 'index($0, part) == 1 { on = 1; next } /^## / { on = 0 }
        on && /^```/ { code = !code; next } on && code' "$2"
}
follow() { # what, commands: one by one, Enter at every question
    local line
    while IFS= read -r line; do
        [ -n "$line" ] || continue
        yes "" 2> /dev/null | bash -c "$line" > /tmp/said 2>&1
        if [ "${PIPESTATUS[1]}" = 0 ]; then ok "$1: $line"; else bad "$1: $line"; fi
    done <<< "$2"
}
knows_key() { pacman-key --list-keys 2> /dev/null | grep -c "$fingerprint"; }
gone() {
    is "$1: Sash is gone" "$(pacman -Qq | grep -c '^sash')" 0
    is "$1: pacman.conf is as before" "$(diff -B /tmp/pacman.before /etc/pacman.conf > /tmp/said && echo same)" same
    is "$1: the key is gone" "$(knows_key)" 0
}
cp /etc/pacman.conf /tmp/pacman.before
follow "page 7" "$(commands "7." /tmp/page)"
is "gpg shows the fingerprint as the page has it" "$(gpg --show-keys --with-fingerprint /tmp/sash.gpg 2> /dev/null | tr -s ' ' | grep -cF "$(sed -n '/^    /s/^ *//p' /tmp/page)")" 1
is "0.0.1 is installed" "$(installed)" 0.0.1-1

echo "== a server that lies: every signature that is not right"
here=/srv/sash-repo/files/x86_64
swap() { # a folder: what the server has from now on
    mv $here "$(mktemp -d /tmp/was.XXXX)/"
    cp -a "$1" $here
    fresh
}
fresh() { # the tester has downloaded nothing yet
    find /var/lib/pacman/sync -name 'sash.*' -delete
    find /var/cache/pacman/pkg -name 'sash-*-0.0.*' -delete
}
mallory() { gpg --homedir /tmp/mallory --batch --yes --no-armor --output "$1.sig" --detach-sign "$1" 2> /dev/null; }
mkdir -m 700 /tmp/mallory
gpg --homedir /tmp/mallory --batch --passphrase '' --quick-gen-key "Sash packages" ed25519 sign 1d 2> /dev/null
cp -a $here /tmp/one
core=sash-core-0.0.1-1-x86_64.pkg.tar.zst desktop=sash-desktop-0.0.1-1-x86_64.pkg.tar.zst
again() { pacman -Sy --noconfirm sash-core; }
lie() { # what: pacman and repo-check both refuse it
    refuses "pacman: $1" "sash.*(missing required signature|unknown trust|is unknown|invalid|corrupted)|required key missing from keyring|failed retrieving file .(sash.db.sig|sash-core.*sig)" again
    grep -am1 -E '^error: (sash|required|failed retr)|corrupted' /tmp/said | sed 's/^/        /'
    refuses "repo-check: $1" "the signature is wrong|sig could not be downloaded|not the file in the list" repo_check
    swap /tmp/one
}
fresh
works "the honest server, for comparison" again
fresh
mallory $here/sash.db; lie "the list signed by another key"
mv $here/sash.db.sig /tmp/; lie "the list with no signature"
cp $here/sash.files.sig $here/sash.db.sig; lie "the list with another file's signature"
mallory $here/$core; lie "a package signed by another key"
mv $here/$core.sig /tmp/; lie "a package with no signature"
cp $here/$desktop.sig $here/$core.sig; lie "a package with another package's signature"
cp $here/$desktop $here/$core; cp $here/$desktop.sig $here/$core.sig; lie "a package swapped for another, signature and all"
printf x | dd of=$here/$core bs=1 seek=5000 conv=notrunc 2> /dev/null; lie "a package with one byte changed"
: > $here/$core.sig; lie "an empty signature"
is "nothing of that was installed" "$(installed) $(cat /usr/share/sash-toy/version)" "0.0.1-1 0.0.1"

echo "== 0.0.2, stopped at every step of the upload"
# A setsid that kills release.sh at its Nth use: each is one conversation with the server.
cat > /stubs/setsid << 'P'
#!/bin/bash
at=$(($(cat /tmp/at) + 1))
echo $at > /tmp/at
if [ "$at" = "$(cat /tmp/stop-at)" ]; then
    # Up from here: release.sh and the subshells of it.
    one=$PPID scripts=()
    while [ "$one" -gt 1 ]; do
        tr '\0' ' ' < /proc/$one/cmdline | grep -q '^bash .*tools/release.sh' && scripts=("$one" "${scripts[@]}")
        one=$(awk '$1 == "PPid:" { print $2 }' /proc/$one/status)
    done
    kill -KILL "${scripts[@]}"
    exit 1
fi
exec /usr/bin/setsid "$@"
P
chmod 755 /stubs/setsid
touch /tmp/at && chmod 666 /tmp/at
stops=0 broken=0
for stop_at in $(seq 1 40); do
    echo "$stop_at" > /tmp/stop-at
    echo 0 > /tmp/at
    if publish yes p2 > /tmp/said 2>&1; then break; fi
    stops=$((stops + 1))
    fresh
    # A tester who updates right then: the old list or the new one, never an error.
    pacman -Sy > /tmp/said 2>&1 || { broken=1; bad "stopped at step $stop_at"; }
done
rm /stubs/setsid
is "stopped $stops times: updating worked each time" "$broken" 0
is "it really was stopped at many places" "$([ "$stops" -ge 9 ] && echo yes)" yes
is "no unfinished uploads are left" "$(find $files -name '.*' -type f | wc -l)" 0
works "repo-check after all that" repo_check
works "publishing the same again" publish yes p2
follow "page 4" "$(commands "4." /tmp/page)"
is "the tester has 0.0.2" "$(installed)" 0.0.2-1

echo "== the list half renamed (the line drops in the last second)"
cp -a $here /tmp/two
build 0.0.3 p3
for renames in 1 2 3; do
    cat > /stubs/setsid << P
#!/bin/bash
batch=\$(cat)
case \$batch in
    *upload-sash.db*) printf '%s\n' "\$batch" | head -n $((renames + 4)) | /usr/bin/setsid "\$@"; exit 1 ;;
esac
printf '%s\n' "\$batch" | /usr/bin/setsid "\$@"
P
    chmod 755 /stubs/setsid
    refuses "stopped after $renames of 4 renames: it says what to do" "RUN THE SAME COMMAND AGAIN NOW" publish yes p3
    rm /stubs/setsid
    works "and running it again mends it" publish yes p3
    fresh
    works "pacman is content" pacman -Sy
    [ "$renames" = 3 ] || swap /tmp/two
done

echo "== an older server, and numbers"
cp -a $here /tmp/three
swap /tmp/two
works "pacman takes an older signed list (known: it cannot tell)" pacman -Sy
refuses "repo-check can tell" "not what was published last" repo_check
swap /tmp/three
refuses "a lower number" "A lower number reaches nobody" publish yes p2
build 0.0.3 other
refuses "the same number with other files" "published with other files" publish yes other
for v in 4 5 6 7; do
    build 0.0.$v p$v
    publish yes p$v > /tmp/said 2>&1 || bad "publishing 0.0.$v"
done
is "the last 5 versions are kept" "$(cd $here && ls sash-core-*.zst | cut -d- -f3 | tr '\n' ' ')" "0.0.3 0.0.4 0.0.5 0.0.6 0.0.7 "
is "with their signatures, and nothing more" "$(find $here -type f | wc -l)" $((5 * 3 * 2 + 4))
is "and here too" "$(ls $data/releases | wc -l)" 5

echo "== the signing key renewed"
ends() { secrets | awk -F: '$1 == "ssb" { print $7 }'; }
before=$(ends)
works "renew" release_key renew /stick
is "a later end" "$([ "$(ends)" -gt "$before" ] && echo yes)" yes
is "the main key is away again" "$(secrets | awk -F: '$1 == "sec" { print $15 }')" "#"
works "public again" release_key public
save renewed
refuses "packages with the old key file" "holds another key" publish yes p7
build 0.0.8 p8
works "publishing 0.0.8" publish yes p8
fresh
follow "page 4" "$(commands "4." /tmp/page)"
is "the tester has 0.0.8" "$(installed)" 0.0.8-1
is "and the new end of the key" "$(gpg --homedir /etc/pacman.d/gnupg --batch --with-colons -k "$fingerprint" 2> /dev/null | awk -F: '$1 == "sub" { print $7 }')" "$(ends)"

echo "== a new address: one line here, one command for the tester"
sed -i 's|^address=.*|address=http://moved.test:8090|' .config/sash-release
build 0.0.9 p9
refuses "README.md still has the old address" "names the upload server" publish yes p9
own sed -i 's/packages.test/moved.test/' $tree/README.md
save "the new address"
works "publishing 0.0.9" publish yes p9
follow "release.md 6" "$(commands "6." $tree/docs/release.md | sed 's|https://NAME|http://moved.test:8090|')"
is "the tester's settings have the new address" "$(grep -A2 '^\[sash\]' /etc/pacman.conf | tail -1)" "Server = http://moved.test:8090/x86_64"
is "and no other line changed" "$(diff /tmp/pacman.before /etc/pacman.conf | grep -c '^<')" 0
fresh
follow "page 4" "$(commands "4." /tmp/page)"
is "the tester has 0.0.9" "$(installed)" 0.0.9-1

follow "page 8" "$(commands "8." /tmp/page)"
gone "by hand"

echo "== get-sash.sh, as a tester with sudo"
pacman -Rns --noconfirm oo7 > /tmp/said 2>&1
useradd -m tester
echo "tester ALL=(ALL) NOPASSWD: ALL" > /etc/sudoers.d/tester
# GitHub's place: another server than the packages'.
# The stand-in for systemd: polkit's unit is there when /tmp/unit is, and /tmp/active says it runs.
cat > /usr/local/bin/systemctl << 'P'
#!/bin/sh
echo "$*" >> /tmp/systemctl
case "$*" in
    "cat polkit-agent-helper.socket") [ -e /tmp/unit ] ;;
    "is-active --quiet polkit-agent-helper.socket") [ -e /tmp/active ] ;;
    "start polkit-agent-helper.socket") [ "$(id -u)" = 0 ] && [ ! -e /tmp/broken ] && touch /tmp/active ;;
    "reload ssh") kill -HUP "$(cat /run/sshd.pid)" && sleep 0.5 ;;
    *) exit 1 ;;
esac
P
touch /tmp/unit /tmp/systemctl && chmod 666 /tmp/systemctl
started() { # what it asked systemd to do since the last time, but for looking
    grep -vE '^(cat|is-active|is-enabled) ' /tmp/systemctl | tr '\n' ' '
    : > /tmp/systemctl
}
mkdir /tmp/github && cp $tree/tools/get-sash.sh /tmp/github/
(cd /tmp/github && exec python3 -m http.server 8091 > /dev/null 2>&1) &
sleep 1
new=http://moved.test:8090
get() { # what is typed, arguments
    local typed=$1
    shift
    printf "$typed" | runuser -u tester -- env HOME=/home/tester bash /home/tester/get-sash.sh "$@"
}
untouched() { # nothing of it is left or was ever done
    is "$1: nothing changed" "$(cmp /etc/pacman.conf /tmp/conf && echo same) $(pacman -Qq | grep -c '^sash') $(knows_key)" "same 0 0"
}
# A pacman.conf as CachyOS has it: several architectures, own repositories first, comments.
mkdir /cachy /after && repo-add -q /after/after.db.tar.zst > /dev/null
(cd /home/owner && own mkdir kr && cat > kr/PKGBUILD << 'P'
pkgname=other-keyring
pkgver=1
pkgrel=1
arch=(any)
provides=(org.freedesktop.secrets)
package() { install -d "$pkgdir/usr/share/other"; }
P
cd kr && own env PKGDEST=/home/owner/kr PKGEXT=.pkg.tar.zst makepkg -d) > /tmp/said 2>&1 || bad "the other keyring"
repo-add -q /cachy/cachyos-v3.db.tar.zst /home/owner/kr/*.pkg.tar.zst > /dev/null
cp /home/owner/kr/*.pkg.tar.zst /cachy
echo 'Server = file:///cachy' > /etc/pacman.d/cachyos-v3-mirrorlist
sed -i -e 's/^Architecture.*/Architecture = x86_64 x86_64_v3/' \
    -e '0,/^\[core\]/s|^\[core\]|# cachyos repos\n[cachyos-v3]\nSigLevel = Optional TrustAll\nInclude = /etc/pacman.d/cachyos-v3-mirrorlist\n\n&|' /etc/pacman.conf
printf '\n#[custom]\n#SigLevel = Optional TrustAll\n#Server = file:///home/custompkgs\n' >> /etc/pacman.conf
cp /etc/pacman.conf /tmp/conf
cp /etc/os-release /tmp/os-release
rm /etc/os-release
printf 'NAME="CachyOS Linux"\nID=cachyos\nID_LIKE=arch\n' > /etc/os-release
is "it is CachyOS's list of repositories" "$(pacman-conf --repo-list | head -1)" cachyos-v3

page_1=$(commands "1." /tmp/page | sed -e 's|https://raw.githubusercontent.com/C1ht/sash/main/tools|http://packages.test:8091|')
is "the page has one command" "$(wc -l <<< "$page_1")" 1
tester_types() { printf 'yes\n\n' | runuser -u tester -- env -C /home/tester HOME=/home/tester "$1" -c "$page_1"; }
works "the page's command, in bash" tester_types bash
grep -c 'Enter a number' /tmp/said > /tmp/asked
is "installed" "$(installed)" 0.0.9-1
is "with oo7 and no other keyring, and pacman asked for none" "$(pacman -Qq oo7) $(pacman -Qq gnome-keyring 2> /dev/null) $(cat /tmp/asked)" "oo7  0"
is "polkit's helper was started once, never switched on" "$(started)" "start polkit-agent-helper.socket "
is "only our three lines were added" "$(diff /tmp/conf /etc/pacman.conf | grep '^[<>]' | tr '\n' ' ')" ">  > [sash] > SigLevel = Required > Server = http://packages.test:8090/x86_64 "
is "the copy is the file from before" "$(cmp /tmp/conf /etc/pacman.conf.before-sash && echo same)" same
works "a second run, with a new address" get 'yes\n\n' $new
is "the helper runs already: left alone" "$(started)" ""
is "still one section, with the new address" "$(grep -c '^\[sash\]' /etc/pacman.conf) $(pacman-conf --repo sash Server)" "1 $new/x86_64"
is "the copy is still the file from before" "$(cmp /tmp/conf /etc/pacman.conf.before-sash && echo same)" same
sed -i '/^\[sash\]/,+2s/^/#/' /etc/pacman.conf
rm /tmp/active && touch /tmp/broken
works "a third, with the section switched off by #, and a helper that does not start" get 'yes\n\n' $new
is "then it says what to do" "$(grep -c 'restart the computer once' /tmp/said) $(grep -c 'Sash is installed. Now' /tmp/said) $(started)" "1 1 start polkit-agent-helper.socket "
rm /tmp/broken /tmp/unit
is "one section, switched on" "$(grep -c '\[sash\]' /etc/pacman.conf) $(pacman-conf --repo sash Server)" "1 $new/x86_64"
printf '\n[after]\nServer = file:///after\n' >> /etc/pacman.conf
works "again, with another repository after ours" get 'yes\n\n' http://packages.test:8090
is "an older polkit without that unit: nothing is started" "$(started)" ""
touch /tmp/unit
is "that one is as it was" "$(tail -3 /etc/pacman.conf | tr '\n' ' ')" " [after] Server = file:///after "
sed -i '/^\[after\]/,$d' /etc/pacman.conf
sed -i '$d' /etc/pacman.conf
cp /usr/bin/sleep /tmp/sash-wm && { /tmp/sash-wm 600 & running=$!; }
sleep 0.3
refuses "--remove while Sash runs" "Sash is running" get 'yes\n\n' --remove
kill $running
refuses "--remove, answered no to pacman" "removed nothing" get 'yes\nn\n' --remove
is "everything is still there" "$(installed) $(grep -c '^\[sash\]' /etc/pacman.conf) $(knows_key)" "0.0.9-1 1 1"
works "--remove" get 'yes\n\n' --remove
untouched "--remove"
is "--remove starts nothing" "$(started)" ""
is "oo7 stays, the copy goes" "$(pacman -Qq oo7) $(ls /etc/pacman.conf.before-sash 2> /dev/null)" "oo7 "
works "--remove with nothing there" get 'yes\n' --remove
untouched "that"

echo "== get-sash.sh, when it must stop"
fresh
refuses "answered no" "Nothing was changed" get 'no\n' $new; untouched "answered no"
refuses "no answer at all" "Nothing was changed" get '' $new; untouched "no answer"
refuses "as root" "without sudo" bash /home/tester/get-sash.sh $new
refuses "no address" "address is missing" get 'yes\n'
refuses "a bad address" "is not an address" get 'yes\n' 'http://x/;id'
refuses "a file address" "is not an address" get 'yes\n' file:///srv
refuses "a wrong option" "use: bash" get 'yes\n' --help
refuses "piped into bash" "save this script" sh -c 'runuser -u tester -- bash < /home/tester/get-sash.sh'
refuses "nobody there" "does not answer" get 'yes\n' http://moved.test:9
head -c 6000 /home/tester/get-sash.sh > /tmp/half
runuser -u tester -- bash /tmp/half $new > /tmp/said 2>&1; untouched "half a download"
printf 'ID=debian\n' > /etc/os-release
refuses "Debian" "not Arch Linux" get 'yes\n' $new
printf 'ID=cachyos\nID_LIKE=arch\n' > /etc/os-release
touch /var/lib/pacman/db.lck
refuses "pacman is busy" "pacman is busy" get 'yes\n' $new
rm /var/lib/pacman/db.lck
cp $files/sash.gpg /tmp/right.gpg
gpg --homedir /tmp/mallory --batch --export > $files/sash.gpg 2> /dev/null
refuses "another key on the server" "NOT SASH'S KEY" get 'yes\n\n' $new; untouched "another key"
cat /tmp/right.gpg >> $files/sash.gpg
refuses "another key beside the right one" "NOT SASH'S KEY" get 'yes\n\n' $new; untouched "two keys"
head -c 100 /tmp/right.gpg > $files/sash.gpg
refuses "a broken key file" "NOT SASH'S KEY" get 'yes\n\n' $new; untouched "a broken key"
cat /tmp/right.gpg > $files/sash.gpg
started > /dev/null
cp -a $here /tmp/nine
mallory $here/sash.db
refuses "the list signed by another key: pacman fails" "Sash was not installed" get 'yes\n\n' $new; untouched "pacman failed"
swap /tmp/nine
refuses "answered no to pacman" "Sash was not installed" get 'yes\nn\n' $new; untouched "pacman, no"
stopped() { (echo yes; sleep 25) | runuser -u tester -- timeout -s INT 12 bash /home/tester/get-sash.sh $new; }
refuses "Ctrl+C at pacman's question" "Sash was not installed" stopped; untouched "Ctrl+C"
rm -f /var/lib/pacman/db.lck
is "nothing was started where nothing was installed" "$(started)" ""

echo "== get-sash.sh, with another keyring there"
pacman -Rns --noconfirm oo7 > /tmp/said 2>&1
pacman -S --noconfirm other-keyring > /tmp/said 2>&1 || bad "the other keyring"
own $tree/tools/release.sh --installer > /home/tester/get-sash.sh
works "the script with the address in it" get 'yes\n\n'
is "it names the one that stays" "$(grep -c 'other-keyring stays in use' /tmp/said)" 1
is "and adds no second" "$(installed) $(pacman -Qq other-keyring) $(pacman -Qq oo7 2> /dev/null)" "0.0.9-1 other-keyring "

echo "== a server that is down, then removing"
kill "$web"
fresh
refuses "pacman -Syu stops, as the page says" "failed to synchronize all databases" pacman -Syu --noconfirm
refuses "release.sh stops too" "does not come back" publish yes p9
page_1=$(commands "6." /tmp/page)
works "page 6: $page_1" tester_types bash
untouched "page 6"
works "setup.sh remove" sh /opt/sash-repo/setup.sh remove
is "nothing of it is left" "$(ls -d /opt/sash-repo /srv/sash-repo /etc/ssh/sash-upload.keys /etc/ssh/sshd_config.d/50-sash-upload.conf 2> /dev/null | wc -l) $(grep -c sash-upload /etc/passwd)" "0 0"
works "sshd still has good settings" /usr/sbin/sshd -t

echo
if [ "$failed" = 0 ]; then echo "ok: $count checks"; else echo "FAILED"; fi
exit "$failed"
