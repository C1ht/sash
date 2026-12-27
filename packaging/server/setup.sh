#!/bin/sh
# SPDX-License-Identifier: Apache-2.0
#
# Sets up Sash's package server on the owner's own server; the owner runs it there, as root
# (docs/release.md). Running it again is harmless and takes over changed files.
#
# The file server is one container, with Docker Compose (compose.yaml) or, where there is no
# Docker, with podman: root's, started by systemd as sash-repo.service, with the same limits.
# No other container, network, volume or setting of either is touched.
#
# - /opt/sash-repo: these files, and the port in .env.
# - /etc/containers/systemd/sash-repo.container: with podman, what systemd starts.
# - /srv/sash-repo/files: the packages.
# - The user sash-upload: sftp with the one key given here, into that folder only. No shell,
#   no password, no forwarding, and it cannot change its own key.
# Usage: sh setup.sh 'ssh-ed25519 AAAA...'   (the public half of the upload key)
#        sh setup.sh remove                  takes all of it away, the packages too
# SASH_REPO_PORT: the port, 8090 when never set.
set -eu
home=/opt/sash-repo data=/srv/sash-repo user=sash-upload
rules=/etc/ssh/sshd_config.d/50-sash-upload.conf keys=/etc/ssh/sash-upload.keys
unit=/etc/containers/systemd/sash-repo.container

stop() { echo "setup.sh: $1" >&2; exit 1; }
reload_ssh() {
    systemctl reload ssh 2> /dev/null || systemctl reload sshd ||
        stop "sshd could not be told to read its settings again"
}

# podman can answer to the name docker; it is asked by its own name then.
has_docker() {
    docker --version 2> /dev/null | grep -qi '^docker' && docker compose version > /dev/null 2>&1
}

[ "$(id -u)" = 0 ] || stop "run it as root (sudo sh setup.sh ...)"
[ $# = 1 ] || stop "which upload key? sh setup.sh 'ssh-ed25519 AAAA...'"

if [ "$1" = remove ]; then
    if [ -f "$unit" ]; then
        systemctl stop sash-repo.service || stop "the file server could not be stopped"
        rm -f -- "$unit"
        systemctl daemon-reload
        # Only what setup.sh brought here itself, and only if nothing else uses it by now.
        if [ -f "$home/image" ]; then podman rmi "$(cat "$home/image")" > /dev/null 2>&1 || true; fi
        if [ -f "$home/made-folder" ]; then rmdir /etc/containers/systemd 2> /dev/null || true; fi
    elif [ -f "$home/compose.yaml" ] && has_docker; then
        (cd "$home" && docker compose down) || stop "the container could not be stopped"
    fi
    rm -f -- "$rules" "$keys"
    reload_ssh
    if id "$user" > /dev/null 2>&1; then
        # An upload that is still open ends with it.
        loginctl terminate-user "$user" 2> /dev/null || true
        sleep 1
        userdel "$user" 2> /dev/null || userdel -f "$user" 2> /dev/null || stop "the user $user could not be removed; run this again"
    fi
    rm -rf -- /srv/sash-repo /opt/sash-repo
    echo "Removed."
    exit 0
fi

echo "$1" | grep -Eq '^(ssh-ed25519|sk-ssh-ed25519@openssh.com) [A-Za-z0-9+/=]+( [^"]*)?$' ||
    stop "that is not the public half of an ed25519 key (it starts with ssh-ed25519)"
if has_docker; then
    with=docker
elif command -v podman > /dev/null && [ -d /run/systemd/system ]; then
    with=podman
    [ -f "$unit" ] || ! podman container exists sash-repo ||
        stop "there is a container called sash-repo already, and it is not ours. Nothing was changed."
else
    stop "neither Docker Compose nor podman with systemd is here"
fi
sshd=$(command -v sshd || echo /usr/sbin/sshd)
"$sshd" -t || stop "sshd's settings are broken already; mend them first"

port=${SASH_REPO_PORT:-$(sed -n 's/^SASH_REPO_PORT=//p' "$home/.env" 2> /dev/null || true)}
port=${port:-8090}
case $port in *[!0-9]*) stop "the port must be a number" ;; esac
# Taken by something else, also when it listens on one address only. Ours may hold it.
ours=
[ ! -f "$home/.env" ] || ours=$(sed -n 's/^SASH_REPO_PORT=//p' "$home/.env")
if [ "$port" != "$ours" ] && [ -n "$(ss -Hltn "sport = :$port")" ]; then
    ss -Hltnp "sport = :$port" >&2
    stop "port $port is taken by the program above. Nothing was changed. Take another: SASH_REPO_PORT=8091 before 'sh'."
fi

here=$(cd "$(dirname "$0")" && pwd)
install -d -m 755 "$home"
for file in setup.sh compose.yaml nginx.conf; do
    [ "$here" = "$home" ] || install -m 644 "$here/$file" "$home/$file"
done
echo "SASH_REPO_PORT=$port" > "$home/.env"

id "$user" > /dev/null 2>&1 ||
    useradd --system --no-create-home --home-dir / --shell /usr/sbin/nologin "$user"
# No password fits, but the account is not locked: sshd may refuse a locked one.
usermod -p '*' "$user"
# sshd insists: the folder it shuts the user into is root's; the one inside is theirs.
install -d -o root -g root -m 755 "$data"
install -d -o "$user" -g "$(id -g "$user")" -m 755 "$data/files"

echo "restrict $1" > "$keys"
chmod 644 "$keys"
mkdir -p /etc/ssh/sshd_config.d
cat > "$rules" << END
# Sash's package uploads (/opt/sash-repo/setup.sh).
Match User $user
    AuthorizedKeysFile $keys
    AuthenticationMethods publickey
    PasswordAuthentication no
    ChrootDirectory $data
    ForceCommand internal-sftp -d /files -u 0022
    DisableForwarding yes
    PermitTTY no
Match all
END
undo() { rm -f -- "$rules" "$keys"; stop "$1 Uploads are not set up; nothing else changed."; }
"$sshd" -t || undo "sshd does not take the settings."
said=$("$sshd" -T -C "user=$user,host=x,addr=192.0.2.1")
echo "$said" | grep -qi "^chrootdirectory $data\$" ||
    undo "/etc/ssh/sshd_config does not read sshd_config.d (it needs the line: Include /etc/ssh/sshd_config.d/*.conf)."
if echo "$said" | grep -Eqi '^(allowusers|allowgroups) '; then
    echo "NOTE: this server lets only some people in by ssh (AllowUsers or AllowGroups)."
    echo "      Add $user there, or the upload is refused."
fi
reload_ssh

if [ "$with" = docker ]; then
    cd "$home"
    docker compose up -d --remove-orphans
    sleep 2
    [ -n "$(docker compose ps -q --status running)" ] ||
        { docker compose logs --tail 5; stop "the file server does not run"; }
else
    # One place for the image: compose.yaml.
    image=$(sed -n 's/^ *image: *//p' "$home/compose.yaml")
    if ! podman image exists "$image"; then
        podman pull -q "$image" > /dev/null || stop "the nginx image could not be downloaded"
        echo "$image" > "$home/image"
    fi
    [ -d /etc/containers/systemd ] || { mkdir -p /etc/containers/systemd; touch "$home/made-folder"; }
    # The same as compose.yaml says, in podman's words.
    cat > "$unit" << END
# Sash's package files (/opt/sash-repo/setup.sh).
[Unit]
Description=The file server for Sash's packages
Wants=network-online.target
After=network-online.target

[Container]
ContainerName=sash-repo
Image=$image
Pull=never
Entrypoint=nginx
Exec=-c /etc/nginx/sash.conf -g "daemon off;"
User=101
Group=101
ReadOnly=true
ReadOnlyTmpfs=false
DropCapability=all
NoNewPrivileges=true
PidsLimit=32
PodmanArgs=--memory=64m
PublishPort=$port:8080
Volume=$data/files:/files:ro
Volume=$home/nginx.conf:/etc/nginx/sash.conf:ro
Tmpfs=/tmp:size=8m,mode=1777
# Only what stops it from starting; never a visitor (nginx.conf).
LogDriver=journald

[Service]
Restart=always
RestartSec=5

[Install]
WantedBy=multi-user.target
END
    systemctl daemon-reload
    systemctl restart sash-repo.service || true
    sleep 2
    systemctl is-active --quiet sash-repo.service ||
        { journalctl CONTAINER_NAME=sash-repo -n 3 --no-pager -o cat; stop "the file server does not run"; }
fi
echo "Ready: port $port hands out $data/files. Check from your own computer, not from here."
if command -v ufw > /dev/null && ufw status 2> /dev/null | grep -q '^Status: active' && [ "$with" = podman ]; then
    echo "NOTE: ufw is on. If your own computer gets no answer: sudo ufw route allow proto tcp to any port 8080"
fi
