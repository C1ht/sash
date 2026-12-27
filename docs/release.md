<!-- SPDX-License-Identifier: Apache-2.0 -->

# Releasing Sash's packages

For the owner: everything here is run by you. An agent never makes, sees or uses the real key,
never logs in to the server and never publishes. Run the commands in Sash's folder, one at a
time. IP is your server's address. The repository's `README.md` may name the web address, in the
command to install Sash; the scripts stop if it is in any other file here, or if the upload login
is in any file at all.

## 1. The key (once)

The key proves that packages are yours. Whoever has it and its passphrase can put anything on
your users' computers. You need a USB stick, better two.

```sh
tools/release-key.sh make
tools/release-key.sh backup /run/media/$USER/STICK      # the stick's own folder
tools/release-key.sh main-away /run/media/$USER/STICK
tools/release-key.sh public
```

- `make` asks for a new passphrase in the terminal, on two lines (Tab goes to the second). A long
  one you will remember; it can
  never be recovered. It asks once more to unlock the key.
- `backup` writes the folder `sash-key` on the stick: the key behind its passphrase, and
  `revocation.rev`, which needs none. Do it again with a second stick **before** `main-away`, and
  keep the two in different places.
- `main-away` tries the copy with your passphrase, then takes the main key off this computer. The
  signing key stays, good for 2 years.
- `public` puts the public half in `packaging/arch/keyring`. Commit it; it is meant to be seen.

## 2. The packages

```sh
tools/build-packages.sh ~/sash-packages
tools/check-packages.sh ~/sash-packages
```

The first folder must be new or empty. The version must be higher than the last one published
(`Cargo.toml` and `packaging/arch/PKGBUILD`). Only what passed the second command can be published.

## 3. The server (once)

Beside what runs there already; Ingressi and every other container are not touched. It works with
Docker Compose or, where there is no Docker, with podman and systemd. A key for uploads only,
made on this computer (`release.sh` uses it from here, so not one made inside an SFTP app):

```sh
ssh-keygen -t ed25519 -f ~/.ssh/sash-upload -C sash-upload
scp -r packaging/server root@IP:sash-server
ssh -t root@IP "sh sash-server/setup.sh '$(cat ~/.ssh/sash-upload.pub)'"
```

If you log in as another user than root, write `sudo sh` instead of `sh`. The folder may also be
copied with any SFTP app. If the port is taken, `setup.sh` says by what and changes nothing. When it
is ready, `curl -I http://IP:8090/` on this computer must answer `403 Forbidden`: the server is
there, and lists nothing. Then tell this computer:

```sh
printf 'address=http://IP:8090\nupload=sash-upload@IP\nupload_key=~/.ssh/sash-upload\n' > ~/.config/sash-release
chmod 600 ~/.config/sash-release
```

If ssh there uses another port than 22: `scp -P PORT`, `ssh -p PORT`, and a line
`upload_port=PORT` in the file.

- **No answer?** Your provider may have a firewall of its own, in its web page: open TCP 8090 there.
  With podman and ufw also: `sudo ufw route allow proto tcp to any port 8080` (8080 is right: it
  is the port inside the container). Docker opens the port past ufw by itself.
- It starts again by itself after a restart of the server. With podman it is a service like any
  other: `systemctl status sash-repo`.
- The server cannot forge a package: it never has the signing key. It keeps no log of visitors
  (the hosting company may).
- With plain http, others on the line can see which files somebody fetches, and could hold updates
  back. They cannot change a package: the signature would be wrong.
- **To remove all of it**, packages included: `ssh -t root@IP sh /opt/sash-repo/setup.sh remove`

## 4. Publish

First into a folder on this computer, to see it work with no server:

```sh
mkdir ~/sash-try
tools/release.sh --to ~/sash-try ~/sash-packages
```

Then for real:

```sh
tools/release.sh ~/sash-packages
```

It asks for the passphrases, shows what will be published, and waits for you to type `yes`. Nobody
sees anything new until the very last step. If it stops for any reason, run the same command
again. It keeps the last 5 versions on the server, and the signed files in
`~/.local/share/sash-release`. `tools/repo-check.sh` looks at the server from
outside whenever you like.

A bad release cannot be taken back: publish the older code under a **higher** number.

## 5. The tester

```sh
tools/release.sh --tester > ~/try-sash.md
```

Send that file yourself, not through the server: it holds the fingerprint they compare. Its one
command fetches `tools/get-sash.sh` from GitHub's `main`, so push first. Without GitHub, send the
script itself; they run `bash get-sash.sh`:

```sh
tools/release.sh --installer > ~/get-sash.sh
```

Never put the script on the server: whoever has the server could then choose the key.

## 6. A domain with https, later

Point the domain at the server, let your proxy send it to port 8090, and change **one line**,
`address=`, in `~/.config/sash-release`. Change the address in `README.md`'s command too, and push
it. Testers run `bash get-sash.sh https://NAME`, or this;
leave port 8090 open until they have:

```sh
sudo sed -i '/^\[sash\]$/,/^Server/s|^Server = .*|Server = https://NAME/x86_64|' /etc/pacman.conf
```

## 7. If something happens to the key

- **It ends in under 60 days** (`release.sh` says so): `tools/release-key.sh renew
  /run/media/$USER/STICK`, then `public`, commit, and a release **before** the last day. Who has
  not updated by then must fetch the key again (part 1 of their page).
- **Somebody may have the signing key or the server:** publish nothing, and tell the testers to
  put a `#` before their `[sash]` lines. Then ask for help before using `revocation.rev`: it
  cannot be undone, and ends the key for everybody.
- **The passphrase is lost:** make a new key; every tester has to trust it by hand.
