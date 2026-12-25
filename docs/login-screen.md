<!-- SPDX-License-Identifier: Apache-2.0 -->

# The login screen: sash-greeter

Rules: CLAUDE.md, "Login screen (owner, 2026-12-16)"; Sash's own display manager instead
of greetd: the owner, 2026-12-23. The display manager, how to try it, how to switch to it
and how to get back: docs/sash-dm.md. Design: docs/design.md, "LOGIN SCREEN". Trust:
docs/trust.md, "The login screen".

## How it fits together

- sash-dm (root) owns the terminal, PAM, the logind sessions and the switch to the user.
- It starts `sash-wm --greeter` as its own unprivileged user, `sash-dm`. sash-wm starts
  only /usr/bin/sash-greeter, which shows the lock screen's look with a user picker and a
  session picker, and talks to sash-dm over a socket handed down to it (`SASH_DM_FD`;
  sash-shell/src/dm.rs).
- The answers go to sash-dm; once PAM lets the user in, the greeter sends the file name of
  the chosen session (one of /usr/share/wayland-sessions/*.desktop; sash-dm reads the file
  itself), remembers the choices and exits with 0. sash-wm exits, and sash-dm starts the
  session. Any other end of sash-greeter is an error: sash-wm starts it again.
- sash-dm going away ends the greeter (with an error, so nothing is taken for a login).
- A login refused before a question was asked (no PAM service, logins switched off) is
  tried again every 3 s, not at once.
- data/sash.desktop is Sash's own session file (`/usr/bin/sash-wm --backend drm`), so
  Sash is listed by sash-greeter, ly, GDM or SDDM.
- It is the chosen user's lock screen (owner, 2026-12-23): their shell shares what it is
  drawn from and works by in `/var/lib/sash/greeter/<uid>/`, and keeps it up to date while
  they are logged in: `background.png` (or `.jpg`, `.svg`), `keyboard` (layout and variant)
  and `look` (a `key=value` a line: the preset's widgets, cities, clock and date; the
  appearance, accent, font size, 24-hour clock and animations; night light, cursor size,
  pointer, key repeat, and each display's scale, orientation and place with the main one).
  No path, name or notification is in it (docs/trust.md). A new look is written 1 s after
  the settings change, never a display change still on trial. Someone who has not logged in
  to Sash since gets the lock screen with nothing chosen.
- The settings among them are asked of sash-wm when a person is chosen and set back to the
  defaults for the next one; sash-wm keeps none of them.
- The last user and session are kept in the greeter user's own state folder
  (`$XDG_STATE_HOME`, else `$HOME/.local/state`, then `sash-greeter/last`, mode 0600)
  when it can be written; nothing is lost when it cannot. It is the only folder of its home
  that user may write (docs/sash-dm.md, "Threat model").
- What a user shared is taken from the file as opened (their own, regular, writable by
  nobody else, no link, never waited for): the picture at most 32 MiB and 8192 a side. Their
  shell shares a copy 3840 wide or high of a larger one.
- It says hello to sash-dm once its first picture was on the screen.
- Users: /etc/passwd accounts with a UID from 1000 to 59999 and a login shell (not
  nologin or false), at most 8. Pictures: AccountsService on the system bus
  (`FindUserByName`, the user's `IconFile`), only files under
  /var/lib/AccountsService/icons/, at most 1 MiB, PNG or JPEG.

- The folder where each user's shell shares their lock screen's look is
  /var/lib/sash/greeter (1777: like /tmp, everyone writes only their own folder in it).
  Log in to Sash once, and the login screen has it from then on. Only the shell of a session
  that sash-wm runs shares (SASH_OWN_SESSION=1). Before 2026-12-24 every sash-shell did, also
  one in a window and the real one that sash-wm's tests start: with their empty settings they
  took the owner's picture and keyboard layout away, and the login screen showed the stand-in.
- When the chosen user has no picture there, the log says why, in fixed words ("the picture is
  the stand-in: ..."): nothing shared, no picture shared, or a folder or file that is refused,
  too large, unreadable or no picture.
- sash-greeter makes no core files and is not dumpable, as sash-dm.

## Seen working, and not

The tests play sash-dm over a socket pair, with made-up users. Against the real one it runs in
a virtual machine: docs/sash-dm.md, "Tests" and "What has not been seen working".
