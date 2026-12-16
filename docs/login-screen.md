<!-- SPDX-License-Identifier: Apache-2.0 -->

# The login screen: greetd and sash-greeter

Rules: CLAUDE.md, "Login screen (owner, 2026-12-16)"; the decision:
docs/display-manager-investigation.md, part 1, with the owner's answers. Design:
docs/design.md, "LOGIN SCREEN". Trust: docs/trust.md, "The login screen".

## How it fits together

- greetd (root) owns the VT, PAM (its `greetd` service, which includes `login`), the
  logind session and the switch to the user. Sash writes no root code.
- greetd starts `[default_session] command` as its own user: `sash-wm --greeter`
  (tools/greetd/config.toml). sash-wm starts only /usr/bin/sash-greeter, which shows
  the lock screen's look with a user picker and a session picker, and talks to greetd
  over the socket in `GREETD_SOCK`.
- The password goes to greetd (`post_auth_message_response`); on success the greeter
  sends `start_session` with the chosen session's Exec (from
  /usr/share/wayland-sessions/*.desktop, split per the Desktop Entry spec by Sash) and
  `XDG_SESSION_TYPE=wayland`. greetd itself runs the session through a shell: it joins
  `cmd` with spaces into `/bin/sh -c "exec ..."` (after sourcing /etc/profile and
  ~/.profile when its `source_profile` is on), so the greeter single-quotes every
  argument first and the shell gives back exactly that argv (tested against /bin/sh); then exits with 0; sash-wm exits; greetd
  starts the session as the user. When the session ends, greetd starts the login
  screen again.
- data/sash.desktop is Sash's own session file (`/usr/bin/sash-wm --backend drm`), so
  Sash is listed by sash-greeter, ly, GDM or SDDM.
- The last user and session are kept in the greeter user's own state folder
  (`$XDG_STATE_HOME`, else `$HOME/.local/state`, then `sash-greeter/last`, mode 0600)
  when it can be written; nothing is lost when it cannot.
- Users: /etc/passwd accounts with a UID from 1000 to 59999 and a login shell (not
  nologin or false), at most 8. Pictures: AccountsService on the system bus
  (`FindUserByName`, the user's `IconFile`), only files under
  /var/lib/AccountsService/icons/, at most 1 MiB, PNG or JPEG.

## What was checked, and what was not

- greetd's protocol (greetd-ipc(7)), command line (greetd(1)) and configuration
  (greetd(5)) were read from greetd's master branch on its GitHub mirror on 2026-12-16
  (sr.ht did not answer), not from a 0.10.x release. Nothing was run against a real
  greetd: the tests use a fake greetd on a socket in a temporary folder.
  - Messages: a 32-bit length in native byte order, then UTF-8 JSON. The requests and
    replies Sash uses are as documented there.
  - After `auth_error` the greeter sends `cancel_session` and starts over with
    `create_session`; the manual only says the error "is not fatal". Unverified whether
    greetd needs the cancel (it is harmless if not).
  - Info and error prompts are answered with `"response": null` (the manual: "a
    response does not need to be set").
  - How greetd runs `start_session` was read in its source (session/worker.rs and
    context.rs, master): `cmd` joined with spaces into `/bin/sh -c "exec ..."` (hence
    the quoting above); each `env` entry is put into PAM's environment as given, and
    the session's environment is PAM's. Not seen working on a real greetd.
- Unverified on a real machine: whether greetd's greeter session has XDG_SESSION_ID,
  XDG_SEAT, XDG_VTNR and XDG_RUNTIME_DIR (the example passes `--backend drm` so sash-wm
  does not rely on the first three); whether libseat gets the seat for greetd's user;
  whether greetd restarts the greeter by itself after sash-wm exits with an error.
- greetd's user: `greeter` on Arch (the example's value), `_greetd` on Debian 13.

## The owner's first test (by hand, nothing enabled at boot)

Claude never runs any of this: it needs root, a password and the real display. ly
stays enabled; nothing changes at boot.

1. Build the release binaries (in the repository, as yourself):
   `cargo build --release -p sash-wm -p sash-shell`
   (sash-shell's crate builds both `sash-shell` and `sash-greeter`).
2. Install greetd: `sudo pacman -S greetd`. Do not enable `greetd.service`.
   Check its user: `getent passwd greeter` (if the package names it differently, put
   that name in tools/greetd/config.toml's `user`).
3. Install every Sash program root-owned (sash-wm only starts root-owned programs from
   /usr/bin; Settings, Files and the other apps too, or they do not appear):
   `cargo build --release --workspace`, then
   `tools/install-sash.sh` (it builds the release binaries and asks for sudo once to install them, the session file and the portal files; run it again after every update so the session uses the newest build). It installs only the programs that changed. Apps take the new build at their next window, and the shell restarts by itself a couple of seconds later (once unlocked). sash-wm and the login screen take it at the next login. `tools/install-sash.sh gallery shell` builds and installs only those programs.
   Make the folder where your shell shares the lock screen's picture with the login
   screen (once; like /tmp, each user writes only their own folder in it):
   `sudo install -d -m 1777 /var/lib/sash/greeter`
   Then log in to Sash once (as before, or through the login screen): the shell copies
   the picture there, and the login screen shows it from then on. A blurred picture or
   a plain colour (the lock preset's) is kept as the lock screen draws it, a PNG at the
   lock screen's size, so the login screen matches it.
4. Install the session file:
   `sudo install -o root -g root -m 0644 data/sash.desktop /usr/share/wayland-sessions/sash.desktop`
5. Start greetd as a one-off system service (not from your shell), from the repository:
   `sudo systemd-run --unit=sash-greetd-test -p KeyringMode=shared -p SendSIGHUP=yes /usr/sbin/greetd --config "$PWD/tools/greetd/config.toml"`
   greetd switches to VT 8 and the login screen shows. Nothing is enabled at boot; the
   unit is gone once stopped.
   Not `sudo greetd ...` from a logged-in console (found in the first run, 2026-12-16):
   greetd then runs inside your own login session, logind refuses to open the greeter's
   session inside it, and the greeter user gets no `XDG_RUNTIME_DIR` (sash-wm stops
   with "XDG_RUNTIME_DIR is not set"), no seat and no session id. As a service it runs
   outside any session, as greetd.service would.
6. Pick yourself and a session (Sash or Hyprland), type the password, Enter. A wrong
   password shows the message and the field again.
7. Getting back at any time: Ctrl+Alt+F3 (or any console), log in, and
   `sudo systemctl stop sash-greetd-test` stops greetd and the login screen. Its output
   is in `journalctl -u sash-greetd-test`. ly is still on its own VT.
8. To undo: `sudo rm /usr/bin/sash-greeter /usr/share/wayland-sessions/sash.desktop`
   (and the other binaries if you like); `sudo pacman -R greetd`.

What to look at: the login screen appears on VT 8; the user list and the pictures;
both pickers by keyboard (Tab, Enter, Escape) and pointer; a wrong password; logging
in to Sash and to Hyprland; after logging out, greetd shows the login screen again;
Sleep, and Restart or Power off after their question.
