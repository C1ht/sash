<!-- SPDX-License-Identifier: Apache-2.0 -->

# Arch packages for Sash (investigation, 2026-12-27)

The owner wants other people to be able to install Sash: Arch first, from Sash's own pacman
repository, as single packages or one metapackage, with the login screen optional, updated by
`pacman -Syu` or from Settings > Updates. This lifts the packaging pause of 2026-12-13 for
Arch only. This is a plan: nothing is built, no key is made, no server is touched.

**[V]** means verified here (read in the source, or tried). **[I]** means inferred, not tried.
Values marked PROPOSAL are for the owner to confirm. Sources are at the end.

## In short

- One build makes 11 packages of one version: `sash-desktop` (the metapackage), `sash-core`,
  seven apps, `sash-dm`, `sash-keyring`. They are locked together.
- They are built in a clean container, never with the owner's own build settings.
- They are signed on the owner's computer. The server only holds files and never the key.
- Host: the owner's VPS alone, under a domain name of their own, with GitHub Releases as a
  second mirror. The home server keeps a copy but is not in the path.
- Settings updates the whole system, never Sash alone, through one fixed systemd unit that
  runs pacman. No new program of Sash's runs as root.
- Building and trying everything on the owner's computer comes first and needs no server.

## 1. Names

| Checked | Result |
|---|---|
| Arch's package search, every name below | none exists [V] |
| File lists of core, extra, multilib, cachyos, cachyos-extra-v4 | no file of Sash's is owned by another package [V] |
| AUR | only `sash` clashes: the Stand-alone Shell, with `/usr/bin/sash` [V] |

**Never name a package or a program plain `sash`**; Debian has that shell too. The repository
itself may be called `[sash]`: that is only the name of its database file.

Names: `sash-desktop`, `sash-core`, `sash-text-editor`, `sash-gallery`, `sash-calculator`,
`sash-calendar`, `sash-terminal`, `sash-system-monitor`, `sash-software`, `sash-dm`,
`sash-keyring`.

## 2. The split

### What goes where

Everything `tools/install-sash.sh` installs [V], and the licences it does not install today:

| Package | Files |
|---|---|
| `sash-core` | `/usr/bin/`: `sash-wm`, `sash-shell`, `sash-settings`, `sash-files` |
| | `/usr/share/wayland-sessions/sash.desktop` |
| | `/usr/lib/sash/xwayland/Xwayland` |
| | `/usr/lib/udev/rules.d/60-sash-ddc.rules`, `/usr/lib/modules-load.d/sash-i2c-dev.conf` |
| | `/usr/share/xdg-desktop-portal/portals/sash.portal`, `/usr/share/xdg-desktop-portal/sash-portals.conf` |
| | `50-sash.conf` in `user.slice.d`, `user-.slice.d` and `session-.scope.d` under `/usr/lib/systemd/system/` |
| | `/usr/share/themes/Sash*`, `/usr/share/icons/Sash`, `/usr/share/fonts/sash` |
| | new: `sash-update.service` (part 6) |
| Each app package | its one program in `/usr/bin` |
| `sash-dm` | `/usr/bin/sash-dm`, `/usr/bin/sash-greeter`, `sash-dm.service`, its sysusers and tmpfiles files, `/usr/lib/pam.d/sash-dm` and `sash-dm-greeter` |
| `sash-keyring` | the public key and its trust files in `/usr/share/pacman/keyrings/` |
| `sash-desktop` | nothing; it depends on `sash-core` and the seven apps |
| Every package | its licences in `/usr/share/licenses/<package>/` |

- Files must be in the core: the file dialog is `sash-files --file-chooser` [V].
- `/etc/ananicy.d/sash.rules` is left out. The script installs it only where that folder
  exists; a package cannot do that, and Sash works without it.
- `sash-desktop` names `sash-dm` as optional, so nobody gets a login manager by accident.

### What each needs

From the libraries each program links or opens while running, and the programs it starts by
absolute path [V]; the package split of a few data files is [I].

| Package | Depends on | Optional |
|---|---|---|
| `sash-core` | glibc, libgcc, wayland, libxkbcommon, mesa, libglvnd, libinput, seatd, systemd-libs, systemd, pam, libpipewire, pipewire, pipewire-audio, pipewire-pulse, wireplumber, xorg-xwayland, polkit, pacman-contrib, fakeroot, xdg-desktop-portal, xdg-desktop-portal-gtk, accountsservice, adwaita-cursors, adwaita-icon-theme, hicolor-icon-theme, shared-mime-info, xkeyboard-config, tzdata, coreutils, findutils, noto-fonts, ttf-dejavu | noto-fonts-cjk, noto-fonts-emoji, sound-theme-freedesktop, networkmanager, dnsmasq (hotspot), bluez, udisks2 (drives), oo7 or gnome-keyring, orca, foot (backup terminal), flatpak, pacman-contrib (looks for updates) |
| `sash-gallery` | `sash-core`, gstreamer, gst-plugins-base-libs, gst-plugins-base, gst-plugins-good, glib2 | gst-libav (more formats) |
| `sash-software` | `sash-core`, flatpak | |
| `sash-desktop` | `sash-core` and every app, `org.freedesktop.secrets` (any keyring), noto-fonts-emoji | `sash-dm` |
| `sash-system-monitor` | `sash-core` | nvidia-utils |
| The other apps | `sash-core` | |
| `sash-dm` | `sash-core`, pam, systemd | |

For libinput, seatd, pam, udev, xkbcommon and PipeWire the package should depend on the
library's version (`libinput.so=10-64`), which Arch provides [V]. Then pacman refuses an
upgrade that would leave Sash unable to start. The cost: until Sash is rebuilt, that refusal
also holds back the user's other updates. mesa and GStreamer offer no such version [V].

### Hooks, the user and PAM

Arch's own hooks already do what the script does by hand [V]: create the `sash-dm` user, make
the `/var/lib/sash` folders, reload systemd and udev, load the module, refresh the font and icon
caches. So install scripts are needed only for `sash-keyring` (add the key) and `sash-dm`:

- after installing: say that nothing is enabled, and point to docs/sash-dm.md;
- before removing: warn if it is enabled, since the computer would then start without a login
  screen. No package ever enables, starts or stops a login service.

Sash's PAM files are in `/usr/lib/pam.d`, not `/etc`, so `backup=` is not needed. Someone who
wants their own copies one to `/etc/pam.d`, which wins and is never touched.

### What breaks when an app is not installed

The launcher and dock already hide a missing app, and so are the clock panel's links to Calendar [V].
These need a fix [V]:

| Missing | What happens now | Fix |
|---|---|---|
| Software | Settings' "Update" buttons and app permissions do nothing when pressed | hide them, or say "Install Software" |
| Software | the launcher still offers the catalogue row | check that the program exists |
| Software | the daily automatic update tries to start it | check first |
| Terminal | Super+Enter opens foot; without foot, nothing visible happens | a notification from the shell |
| System monitor | Ctrl+Shift+Escape does nothing | the same notification |
| Any | an app installed later may not show until the shell restarts: the list is read when it starts (not tried) | read it again when `/usr/bin` changes |

Also: the dock's default pins name only other people's programs (foot, Firefox, Nautilus and so
on), none of Sash's [V]. A new user can get a nearly empty dock.

## 3. One version

Every package depends on the others by exact version (`sash-core=0.2.0-1`). A mixed install is
then impossible, but a running session is still mixed for a while:

1. pacman replaces the files.
2. New windows of an app use the new program at once.
3. The shell restarts itself about 2 s after its file settles [V].
4. `sash-wm` stays the old one until the next login.

So for hours or days **new apps and a new shell talk to an old sash-wm**. Clients accept an older
protocol and check versions before newer requests in the places read [V], but no test was found
that runs a new shell against an earlier release's sash-wm. The protocol files changed on 13 days
in December, so this will happen in real use.

- **A test for each release:** the new shell and apps against the previous release's sash-wm.
- **A rule:** a request keeps its meaning once released; a change is a new version.
- **The shell waits** while `/var/lib/pacman/db.lck` exists. pacman deletes the old file and then
  writes the new one in place [V], so for a moment a program is missing or incomplete.
- **Settings says** "Log out to finish the update" when the running sash-wm is not the one on
  disk.

The file dialog's private format has the same problem for a dialog opened in those seconds; it
fails and works on the next try [I]. `sash-dm` already handles a changed format by restarting
itself [V]. A new sash-dm is taken at the next start of the computer.

## 4. Building

One PKGBUILD with `pkgbase=sash` and eleven package functions. One compile, then the files are
sorted into packages.

**The owner's computer must not build them directly.** Its settings compile for its own processor
(`-march=native`, `target-cpu=native`) [V], so the programs would crash on other computers. The
programs built there also contain paths with the home folder's name [V]. Instead:

- **A clean Arch container** (`archlinux:base-devel` with podman, which is installed) or Arch's
  `extra-x86_64-build` (needs devtools and sudo). Recommended: podman, no sudo.
- **Plain x86-64**, no CachyOS packages. Checking the machine code proves nothing, because some
  libraries choose newer instructions while running [V]. The proof is a start in a virtual
  machine with the oldest x86-64 processor type.
- **The pinned Rust.** Sash pins 1.99.1 and Arch has 1.100.1 [V]; the PKGBUILD uses rustup, which
  reads `rust-toolchain.toml`.
- **Source:** a signed git tag. `cargo build --release --frozen` after one fetch step.
- **Paths removed** with `--remap-path-prefix`, and cargo's folder inside the build folder.
- **Repeatable:** fixed `SOURCE_DATE_EPOCH`, build twice, compare. Differences are reported at
  first, not a failure; it is not known yet whether the builds are identical.

`tools/check-release.sh` builds its own programs, so it does not test what is shipped. A new
`tools/check-packages.sh` reads the finished packages: no debug or test markers, no home paths, the
exact file list, owners and modes, no setuid, every linked library covered by a dependency, and
the licences present.

**Licences.** `NOTICE`, `LICENSE`, and the DM Sans, JetBrains Mono, Tabler and Unicode texts are
shipped. The notices of the 368 Rust crates compiled in [V] are missing today, and MIT and BSD ask
for them with binaries. They must be generated (`cargo-about`, a build tool, needs a yes).

**Size [V]**, from today's programs, stripped and compressed: about 45 MB to download and 146 MB
installed for everything. Because all packages share a version, every update is the full 45 MB for
someone with everything. Build time has not been measured; the first build gives it.

## 5. Hosting and signing

### The proposed layout

```
owner's computer            VPS (packages.example.org)        a user's pacman
build, check, sign   --->   plain files over HTTPS     --->   checks the signature
the key stays here          no key, no build
          \------------->   GitHub Releases (second mirror)
```

```ini
[sash]
SigLevel = Required
Server = https://packages.example.org/arch/$arch
Server = https://github.com/C1ht/sash/releases/latest/download
```

### VPS alone, or in front of the home server

| | VPS alone | VPS in front of the home server |
|---|---|---|
| Works when | the VPS is up | the VPS, the home server, the home line and the tunnel are all up |
| Speed | the VPS's line | first download of each file at home upload speed, then from the VPS's cache |
| Home address | not involved | hidden from visitors, but the VPS knows it, and a mistake in DNS shows it |
| Break-in on the VPS | attacker holds public files | also has a way towards the home network, as wide as the tunnel allows |
| Setup | one web server | two servers, a tunnel, a cache and its rules |
| Gains | simple | large disk at home |

**Uptime matters more than it seems.** I tried it: when one repository cannot be reached,
`pacman -Syu` stops with "failed to synchronize all databases" and installs **nothing, for the
whole system** [V]. If Sash's server is down, its users cannot update Arch until it returns or
they remove the section. That is the main reason for fewer parts, and for a second mirror.

**Recommended: the VPS alone.** The large disk at home is not needed: ten versions are about
450 MB. The home server can keep an archive copy. If it is used as the source anyway: the tunnel
starts from home (WireGuard) and reaches only the web server's port; the VPS caches
`*.pkg.tar.zst` for long, never the database for more than a minute, and serves old copies when
home does not answer.

### Traffic

At 45 MB each, if everybody has everything (arithmetic, not a measurement):

| Users | One release | One release a week, per month | Upload at 10 Mbit/s from home |
|---|---|---|---|
| 10 | 0.45 GB | about 2 GB | 6 minutes |
| 100 | 4.5 GB | about 20 GB | 1 hour |
| 1000 | 45 GB | about 195 GB | 10 hours |

### What a break-in can do

With the packages and the database both signed and the key elsewhere:

| Attacker on the VPS or home server | Possible? | Does pacman notice? |
|---|---|---|
| Change a package or the database | no | yes, refused |
| Take the server away | yes | yes; the next mirror is tried [V] |
| **Hold back updates** (keep serving yesterday's) | yes | **no**: "there is nothing to do" |
| **Serve an older signed database** | yes | partly: installed programs are not downgraded, only "local is newer" is printed [V]; a new user would get the old version, silently |
| See who downloads what | yes | no |
| Replace the key instructions, if they are on that server | yes | no, for new users |

Signing with a real key was not tried here (no key was to be made); that a bad signature is
refused is from pacman's documentation and source.

- A second mirror does not fix holding back: pacman uses the first server that answers, even when
  the second is newer [V].
- The database signature could expire, and pacman refuses an expired one [V, source]. But if the
  owner then forgets to renew it, every user's system updates stop. **Not recommended now.**
  Instead `tools/repo-check.sh` on the owner's computer compares what both mirrors serve with what
  was published.
- The key's fingerprint is in the README on GitHub, not only on the VPS.

### Domain name

The address users write down should be the owner's own name, so the host can change with one DNS
entry and no change for users. HTTPS keeps others on the line from seeing which files are fetched
or holding back updates; the signatures still do the real work. If the domain is lost, whoever
takes it can hold back updates but not forge them. So: automatic renewal on.

### Publishing without a broken moment

The order is what matters:

1. Upload the new packages and their signatures. Nobody sees them yet. A published file is never
   overwritten; a fix gets a new number (`-2`).
2. Publish the GitHub mirror (below).
3. Upload the database and its signature **last**, under temporary names, then rename.
4. Download both from outside and compare. Then remove what is older than the versions kept.

`rsync` does the renaming: it writes a hidden temporary file and renames it, and
`--delay-updates` keeps all renames for the end. The database and its signature are still two
files, so someone fetching at that instant can get a mismatch; pacman reports an error, and running
it again works [I].

```sh
# Example only: the owner runs this, as part of one release script.
rsync -t --ignore-existing out/*.pkg.tar.zst out/*.pkg.tar.zst.sig  repo@packages.example.org:x86_64/
rsync -tL --delay-updates  out/sash.db out/sash.db.sig out/sash.files out/sash.files.sig \
                                                                    repo@packages.example.org:x86_64/
```

The upload account is separate, has its own SSH key, cannot log in to a shell and can write only
that folder (`rrsync`, from the rsync package). Its key can put files there but not sign them.

**Going back.** Keep the last 5 versions (PROPOSAL, about 225 MB). A user goes back with
`pacman -U` and the old addresses, every Sash package together. If a release is bad, the owner
publishes the old code under a **higher** number: putting the old database back does nothing for
people who already updated [V].

### Web server, as an example

```
# Caddy: gets and renews the certificate itself; writes no access log unless told to.
packages.example.org {
    root * /srv/sash
    @db path *.db *.db.sig *.files *.files.sig
    header @db Cache-Control "no-cache"
    file_server
}
```

### What the server learns

A web server sees each visitor's network address, the time, the files, and pacman's own line:
its version, "Linux" and the processor type [V]. The file names show which Sash version and apps
someone uses. Recommended: no access log at all. The hosting company may still keep its own, and
the GitHub mirror is under GitHub's rules. Proposed words for the README:

> Updates come from our own server. It sees your network address and which packages you download,
> as any download server does. We keep no log of it. If our server does not answer, pacman uses
> GitHub, which has its own privacy policy. Sash sends nothing else.

This is only true if the owner's server really is set up so, error logs included.

### GitHub Releases as the second mirror

It works. I tried pacman 7.1.0 against two existing repositories on GitHub Releases: the database
and packages came through its redirects, also with `latest/download` [V]. The rules:

- Make each release as a **draft** with every file, then publish it: `latest` changes at once.
  Replacing files in a published release leaves a gap, since GitHub needs the old one deleted first.
- Upload real files named `sash.db` and `sash.db.sig`, not links.
- No version with an epoch (`1:0.2.0`): GitHub renames files with special characters.
- Include the previous version's packages, for people between two downloads.
- Every later release marked "latest" must carry the repository's files.
- Limits: under 2 GiB a file, 1000 files a release, no limit on traffic.

GitHub Pages is not suitable: about 1 GB in size and 100 GB a month.

### The key

- **The main key** is made by the owner, offline if possible, with a long passphrase. It only
  certifies. Two copies on USB sticks, with a revocation certificate, kept apart.
- **A signing subkey** with a passphrase stays on the owner's computer. "Fully offline" is not
  practical for a key used at every release. It lasts 2 years (PROPOSAL).
- **The owner runs the release script** and types the passphrase into gpg's own window. Claude
  writes the script, never runs the signing, and never sees the key or the passphrase.
- **Stolen subkey:** revoke it with the main key, make a new one, ship `sash-keyring`. Users who
  have not updated yet must import the new key by hand. The README says how.

Users trust it once, comparing the fingerprint with the README:

```sh
curl -O https://packages.example.org/sash.gpg
sudo pacman-key --add sash.gpg
sudo pacman-key --finger <fingerprint>      # compare it with the README
sudo pacman-key --lsign-key <fingerprint>
```

Then they add the `[sash]` section and run `sudo pacman -Syu sash-desktop oo7`. Who
already has another keyring leaves `oo7` out and keeps it (named, because pacman's own choice
among the four is a poor one). `sash-keyring` brings later changes. `tools/get-sash.sh` does
all of it (owner, 2026-12-27): fetched from GitHub, never from the packages' server.

## 6. The Updates page

Today it lists Flatpak updates and says that pacman does the rest [V].

### Everything, never Sash alone

Arch supports only full upgrades. An "Update Sash" button would refresh the package lists and
install a Sash built for newer libraries than the system has. So the page has one button, **Update
everything**, and may show Sash's own packages first in the list.

### Running it

| Way | For | Against |
|---|---|---|
| PackageKit | ready-made, in Arch's extra | a large service running as root, reached over D-Bus; its own idea of what may be done without a password |
| `pkexec pacman` from Settings | small; Sash does this with `find` already | the update depends on Settings, which may close or be replaced halfway |
| Sash's own root helper | exact progress | new root code of ours to get wrong |
| **A fixed systemd unit** | no root code of ours; goes on if Settings, the shell or the session ends | progress is read from pacman's text |

Recommended: `sash-update.service`, a file in `sash-core`, never enabled. It runs one fixed command
under a shutdown and sleep block:

```ini
[Service]
Type=oneshot
ExecStart=/usr/bin/systemd-inhibit --what=shutdown:sleep --who=Sash --why="Installing updates" /usr/bin/pacman -Syu --noconfirm --noprogressbar
RuntimeDirectory=sash-update
RuntimeDirectoryPreserve=yes
StandardOutput=truncate:/run/sash-update/output
StandardError=inherit
```

Settings asks systemd to start it. systemd asks polkit (`manage-units`: an administrator's
password [V]), and Sash's own agent shows the prompt. **The unit and prompt have not been tried.**
The prompt will have systemd's general words, "manage system services"; and polkit remembers the
answer for a few minutes, for any service [V, `auth_admin_keep`]. A more exact question would need
root code of ours.

**Threat model.** No input reaches root: no package name, option, path or address. A program of the
user's can ask for the unit, but gets the same password prompt, and at worst a normal update runs.
Who can change what is installed is still decided by `/etc/pacman.conf` and the keys root trusts.
`--noconfirm` means the user does not read pacman's questions; hence the list is shown first.

### Looking for updates

`checkupdates` (pacman-contrib) works without root on its own copy of the package lists. It needs
fakeroot and the network [V, source]. It runs when the page opens, at most once an hour (PROPOSAL),
and with "Check again". Never `pacman -Sy`, which leaves the system half ready. Without
pacman-contrib, the page says what to install (since 2026-12-28 only where Sash was built from source:
`sash-core` depends on both). There is no background check in this plan.

### What can go wrong

| Case | What the page does |
|---|---|
| Another pacman runs, or the lock is left | "Another program is installing software." Never removes the lock |
| A package conflict | pacman's default answer is No, so it stops before changing anything; the page says to run `sudo pacman -Syu` in the terminal |
| Not enough disk space, bad signature, no network | stopped, nothing installed; one plain sentence and the output behind "Show details" |
| A repository does not answer | names it: this blocks everything (part 5) |
| Cancel | only while downloading; once installing there is no Cancel |
| Settings closed, shell restarted, logout | the unit goes on; the page finds it again |
| Power loss | may leave packages half installed; the page cannot repair it. The README says how, from a live USB |
| `.pacnew` files | listed, "to look at when you have time"; Sash never merges them |
| New kernel, systemd or graphics driver | "Restart to finish"; new sash-wm: "Log out to finish" |
| News on archlinux.org that needs work by hand | a link above the button; nothing is fetched by itself |

Never logged by Sash: package names, versions, pacman's output, repository names. pacman keeps its
own `/var/log/pacman.log`, as always. The output file is readable by other users of the computer,
as pacman's log is [V].

### When Sash is not from packages

`pacman -Qqo /usr/bin/sash-wm` tells. If no package owns it, the page says "Sash was installed from
source. Update it with tools/install-sash.sh"; the button still updates the system on Arch, but
only if the unit is there. On anything but Arch, the page stays as it is today.

## 7. Moving the owner's computer

The files are there already and no package owns them, so pacman stops with "exists in filesystem"
[V]. Do not delete them first: the session would lose its programs. pacman can take them over
[V, with a test package]; the paths have **no slash at the front**, with one it does not work [V].

```sh
tools/switch-to-packages.sh DIR             # shows the files, changes nothing
tools/switch-to-packages.sh --install DIR   # a copy of them, then the packages (sudo)
tools/switch-to-packages.sh --back          # the packages away, the files from before back
```

1. Save work. Keep a text terminal logged in (Ctrl+Alt+F3), and the last installed programs copied.
2. Install the packages. The shell restarts itself; windows stay.
3. Log out and in for sash-wm. ly and its session entry are unchanged, and nothing enables sash-dm.
4. `pacman -Qkk` on the Sash packages, and a list of `sash` files that no package owns: at least
   `/etc/ananicy.d/sash.rules`, to keep or remove.

Back again: `--back`, from the text terminal.

After this tools/install-sash.sh **refuses** when a package owns `/usr/bin/sash-wm`, unless told
`--over-packages`. The owner will still want to try new builds: the simplest way is to build
packages from the working tree with a higher number and install those.

## 8. Before strangers run it

### RUSTSEC-2026-0724 in zbus

A message with an unknown header field makes zbus stop reading for good. dbus-broker, which Arch
uses, passes such messages on. It stops a program's D-Bus; it does not give access. For Sash that
is notifications, the tray, portals, password prompts, Wi-Fi and Bluetooth until the shell
restarts. Unlocking uses PAM and should still work [I].

- **Who can send it:** an ordinary program of the same user, which could stop the shell anyway;
  and likely another user of the computer over the system bus [I]. Flatpak's filter refuses such
  messages [V, source], so sandboxed apps behind it cannot.
- **Upgrading is not possible now.** The fix is only in 6.9.0, and version 6 drops the blocking
  interface Sash uses in about 35 places. Worse, the screen reader support holds 5.x:
  `accesskit_unix` 0.24.2 needs zbus 5.19 and atspi 0.29, and atspi 0.30.0 still needs 5.x. Both
  moves are open upstream (AccessKit #881, atspi #391) [V].
- **`closed()` is not enough.** Sash can watch its own connections but not AccessKit's, and
  restarting on each loss would let a bad program use up the shell's 5 starts a minute.
- **A small patch would cover it:** ignore unknown fields in Sash's own copy of 5.19.0. It covers
  AccessKit too, as there is one zbus. A 5.19.1 with this has been asked for upstream (#2264, open,
  no answer yet) [V].

Recommended: a dated exception in `deny.toml` now, so the checks can pass for work on the owner's
computer; before strangers, 5.19.1 if it exists, else the patch. Either needs the owner's yes.
The move to version 6 is its own work, when AccessKit has moved.

Done (owner, 2026-12-27): the patch, in `third_party/zbus`, for the whole tree. What it covers and
when to remove it: `third_party/README.md`; how it was tested: docs/plan.md ("zbus 5.19.0 with a
fix of our own").

### The rest

| Gate | Now |
|---|---|
| Hardware | one real computer (NVIDIA, one wide screen). AMD and Intel graphics, a laptop and two screens are untried on real hardware |
| First start | a new user account with only `sash-desktop` installed: never tried |
| Screen reader | the login screen is not accessible; the README should say so |
| sash-dm | only the owner has used it; described as "for testing" at first |
| Crate licences | missing (part 4) |
| Bug reports | GitHub Issues with a form: version, graphics, how it was installed, what happened. The session log is at `~/.local/state/sash/logs/session.log`; the form says to read it before sending |
| Security reports | a `SECURITY.md` with a private way to report |
| README | says "Packages: none for now"; docs/STATUS.md is out of date |
| Release notes | a short list for each version, with "log out" or "restart" |

**Uninstalling.** `sudo pacman -Rns sash-desktop` removes the programs. pacman never removes what
people made. A page in the README lists the rest, and nothing deletes it automatically:

- `~/.local/state/sash` (state and logs), `~/.cache/sash`;
- `~/.local/share/sash`: **your calendars, so keep a copy**;
- `/var/lib/sash` and the user `sash-dm`, if the login screen was installed;
- the `[sash]` section in `/etc/pacman.conf`, and the key: `pacman-key --delete <fingerprint>`;
- apps from Flathub stay.

If sash-dm is the login screen, enable another one **first**.

## 9. Steps

A report and a stop after each. Steps 1 to 5 need no server, and steps 1 and 2 need no key.

| Step | What | Tests | By the owner |
|---|---|---|---|
| **1. Packages** | The PKGBUILD, the container build, the crate licences, `tools/check-packages.sh`. Measures the build time | the package check; two builds compared; every file of install-sash.sh is in exactly one package | yes to the container image and tools |
| **2. Your computer** | The takeover list; install-sash.sh refuses over packages | the takeover and the way back in a virtual machine first (needs your yes: VM tests are paused) | runs the install, logs out and in |
| **3. Missing apps and mixed versions** | The fixes in part 2; the shell waits for pacman; new shell against the old sash-wm | a test for each missing app; the mixed test; an update while locked | tries removing one app |
| **4. Key and local repository** | The release script; `sash-keyring`; a repository in a folder (`Server = file:///...`) | wrong, missing and old signatures refused, with a throwaway key; an update from one version to the next | makes the real key, keeps the copies, signs |
| **5. Settings > Updates** | The list, the unit, the page (its look needs a design first) | stand-ins for pacman and systemd, never the real ones; every row of part 6; then a real update in a virtual machine | an update from the page |
| **6. Gates** | zbus, first start on a clean account, README, issue form, SECURITY.md, uninstall page | a clean Arch virtual machine with the oldest processor type | reads the README text |
| **7. Server** | The example settings, the upload part of the script, `tools/repo-check.sh`, the GitHub mirror | the script against a folder on this computer; then from outside: both mirrors, one switched off, a publish during a download | domain, VPS, upload account; runs every command there |
| **8. First testers** | Two or three people, one with AMD or Intel graphics, one with a laptop | they install, update once, uninstall | finds them, answers them |
| **9. Open it** | The README's install section | the README followed word by word on a clean system | the announcement |

## 10. Questions for the owner

1. **The packages** as in part 2: Files and Settings in the core, every other app alone, the login
   screen only optional? *Recommended: yes.*
2. **Hosting:** the VPS alone, with the home server only as an archive? *Yes: an unreachable
   repository stops all of a user's system updates.*
3. **GitHub Releases as the second mirror?** *Yes, for the same reason.*
4. **A domain name of your own** for the address? *Yes, before anybody writes the address down.*
5. **No access log** on the server, and the README words in part 5? *Yes.*
6. **The key:** main key offline, a signing key with a passphrase on your computer for 2 years, and
   only you run the release script? *Yes.*
7. **Build in a podman container** with Arch's official image? *Yes; no sudo.*
8. **Library versions as dependencies:** pacman refuses rather than breaking the desktop, but then
   waits for our rebuild? *Yes; you would need to rebuild within days.*
9. **"Update everything" only**, no "update Sash alone"? *Yes; Arch does not support the other.*
10. **The fixed systemd unit** for updating, instead of PackageKit or our own root helper? *Yes.*
11. **`pacman-contrib` optional**, and looking for updates only when the page is open? *Yes.*
    (Changed, owner, 2026-12-28: `sash-core` depends on pacman-contrib and fakeroot.)
12. **zbus:** a dated exception now, and the small patch before strangers if upstream has no
    5.19.1? *Yes to both.*
13. **`cargo-about`** as a build tool for the licence texts? *Yes.*
14. **Virtual machine tests** for steps 2, 5 and 6? *Yes; the first takeover should not be on your
    own computer.*
15. **Default dock pins** for new users: Files, Terminal, Settings, Software, then a browser if
    there is one? *Yes.*
16. **Version numbers:** 0.2.0 for the first packages, then 0.x.y, with a signed tag each time?
    *Yes.*
17. **How often?** *At most once a week, except for security fixes: each is 45 MB per user.*

## Not tried

No package, container, key, signature, systemd unit, polkit prompt, virtual machine or cargo
command was built or run for this. CachyOS users should be able to use the same packages [I].

## Sources

- pacman 7.1.0 source (`dload.c`, `signing.c`, `sync.c`, `add.c`) and its manual pages:
  <https://gitlab.archlinux.org/pacman/pacman>. Tried under fakeroot with a scratch database and a
  toy package on local web servers.
- Arch wiki, read from the package arch-wiki-docs 20261101: System maintenance, Pacman, Pacman/Package
  signing, Pacman/Tips and tricks, Unofficial user repositories. <https://wiki.archlinux.org>
- `checkupdates`: <https://gitlab.archlinux.org/pacman/pacman-contrib>
- GitHub Releases: <https://docs.github.com/en/repositories/releasing-projects-on-github/about-releases>;
  Pages limits: <https://docs.github.com/en/pages/getting-started-with-github-pages/github-pages-limits>
- Caddy: <https://caddyserver.com/docs/automatic-https>,
  <https://caddyserver.com/docs/caddyfile/directives/log>
- The advisory: <https://rustsec.org/advisories/RUSTSEC-2026-0724>; upstream:
  <https://github.com/AccessKit/accesskit/issues/881>, <https://github.com/odilia-app/atspi/pull/391>,
  <https://github.com/z-galaxy/zbus/issues/2264>; Flatpak's filter:
  <https://github.com/flatpak/xdg-dbus-proxy>
- This computer's `/usr/share/libalpm/hooks`, `/etc/makepkg.conf` and polkit's systemd policy;
  this repository at ab90bf4b.
