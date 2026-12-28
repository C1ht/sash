<!-- SPDX-License-Identifier: Apache-2.0 -->
<!-- The page for a tester. Send what "tools/release.sh --tester" prints: it has the address and the key filled in. -->
# Trying Sash

Sash is a new desktop, still being tested. It installs beside the desktop you have; at each login
you choose which one to use.

**Before you start:** save your work, and make a snapshot if your system has them (CachyOS:
Btrfs Assistant or Snapper). These packages come from a small server of our own, not from CachyOS.

## 1. Install

One command, in a terminal:

```sh
curl -fsSLO https://raw.githubusercontent.com/C1ht/sash/main/tools/get-sash.sh && bash get-sash.sh ADDRESS
```

It checks the key of our packages, says what it will do and asks once. Then pacman updates your
whole system, as always on Arch, installs Sash, and asks its own questions. If pacman wants to
**remove** something you use, answer no and tell me. To read the script first: `less get-sash.sh`.

Passwords that apps save are kept by oo7, which comes with it. If you already have GNOME Keyring,
KWallet or another one, that one stays in use. The first time an app saves a password, you choose
one that protects them all. Sash may ask for it once after you log in.

## 2. Start it

Log out. On the login screen, find the list of sessions (often in a corner) and choose **Sash**.
Your present desktop is still in that list. Without a login screen: press Ctrl+Alt+F3, log in, and
type `start-sash`.

- **Super+Space** opens the launcher, **Super+Enter** a terminal, **Super+C** closes a window.
- **Super+Shift+E** leaves Sash at once, without asking.
- **If the screen stays black or stops moving:** Ctrl+Alt+F3 brings a text login. There,
  `loginctl terminate-user $USER` ends everything you have open; or restart the computer. Then
  choose your old desktop.
- **The first time an app saves a password**, Sash asks you to choose one for the keyring. It is
  asked for again after each login, when an app needs it.

## 3. What is untested

Sash has run on **one real computer**: a desktop PC with an NVIDIA card and one screen. Yours has
two graphics chips, and that is untested:

- Sash drives the screens of **one chip only**, normally the one the laptop's own screen is wired
  to (Intel or AMD). Neither has been tried on a real computer.
- A monitor on a port wired to the **other chip stays dark**; on many laptops that is HDMI.
- Untested too: the battery, sleep when you close the lid, and brightness keys.

**CachyOS** has its own builds of some libraries, sometimes newer than those Sash was built with.
pacman then says it "cannot resolve" something and changes nothing. That can also hold up your
other updates until we have built Sash again: tell me, or remove Sash (below).

## 4. Update

```sh
sudo pacman -Syu
```

Or in Settings > Updates, "Update everything" (from version 0.2.2 on).

Then log out and in. If our server is ever down, this command stops for **all** your updates. Put
a `#` before the three `[sash]` lines at the end of `/etc/pacman.conf` until it is back.

## 5. Tell me what happened

What you did, what you saw, and the log: `~/.local/state/sash/logs/session.log` (the time before:
`session-1.log`). Read it before you send it. Our server keeps no record of who downloads what.

## 6. Remove it

Switch Sash's firewall off first, if you switched it on (Settings > Privacy and security); the script
stops and says so if you forget. Then log in to your other desktop.

```sh
bash get-sash.sh --remove
```

(If the file is gone, fetch it again with the first half of the command in part 1.) `oo7` stays,
because your passwords may be in it. Your own Sash files stay in `~/.local/state/sash` and
`~/.local/share/sash` (calendars); delete them yourself if you like.

## 7. By hand instead of the script

```sh
curl -fo /tmp/sash.gpg ADDRESS/sash.gpg
gpg --show-keys --with-fingerprint /tmp/sash.gpg
```

It must show exactly this. **If one character is different, stop and tell me.**

    FINGER PRINT

If it is the same (leave `oo7` out if you have another keyring):

```sh
sudo pacman-key --add /tmp/sash.gpg
sudo pacman-key --lsign-key FINGERPRINT
printf '\n[sash]\nSigLevel = Required\nServer = ADDRESS/x86_64\n' | sudo tee -a /etc/pacman.conf
sudo pacman -Syu sash-desktop sash-keyring oo7
```

On a computer that had no desktop before, restart once. Until then Sash cannot ask for your
password (Settings > Updates says so). The script saves you this.

## 8. Removing it by hand

If you switched the firewall on in Settings > Privacy and security, switch it off there first (or:
`sudo systemctl disable --now sash-firewall`). Else its rules stay until the next restart, and it comes
back on by itself if you install Sash again. ufw and firewalld stay as you left them.

```sh
sudo pacman -Rns sash-desktop sash-keyring
sudo sed -i '/^\[sash\]$/,+2d' /etc/pacman.conf
sudo pacman-key --delete FINGERPRINT
```
