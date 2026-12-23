<!-- SPDX-License-Identifier: Apache-2.0 -->

# sash-dm: Sash's display manager

The owner's decision of 2026-12-23: Sash's own display manager, from scratch, instead of
greetd (superseding option A of docs/display-manager-investigation.md). What the login
screen shows and remembers is in docs/login-screen.md; what sash-wm does for it is in
docs/trust.md, "The login screen".

It has run for real only once, by hand (2026-12-23). Everything below "What has not been seen working" is for the
owner to find out, with "Trying it by hand" first.

## How it works

Three kinds of process, all the one program `/usr/bin/sash-dm`:

| Process | Runs as | Does |
| --- | --- | --- |
| sash-dm | root, started by systemd | Waits. Starts the others, passes questions and answers on, looks after the terminal. Never calls PAM. |
| The login screen's worker (`sash-dm --worker`) | root | Opens a session of class `greeter` for the user `sash-dm` (PAM service `sash-dm-greeter`) and starts `/usr/bin/sash-wm --greeter --backend drm` in it as that user. |
| A login's worker (`sash-dm --worker`) | root | One per attempt. Asks PAM (service `sash-dm`, which is the text console's `login`), opens the session, starts the user's program as the user, waits, closes the session. |

A login, step by step:

1. sash-dm brings its terminal to the front, blanks it, and starts the login screen.
2. The login screen names a user. A new worker checks that this is a person's account and
   asks PAM; PAM's questions go to the login screen and the answers back.
3. PAM says yes. The login screen names a session: a file in /usr/share/wayland-sessions.
   sash-dm reads that file itself.
4. The login screen exits. sash-dm waits until sash-wm is gone and its PAM session is
   closed, so the display and the terminal are free.
5. The worker, which has kept the PAM conversation open, takes the user's groups, opens the
   session, and starts the program: a session of its own (setsid), the user's ids for good (checked: there is no way back to root), at home, with an
   environment built from nothing (PAM's, the locale, HOME, USER, LOGNAME, SHELL, PATH),
   every signal at its default, and no open file but /dev/null and the journal. It has no
   controlling terminal: a Wayland compositor gets its display, its input and its terminal
   from logind, by the session PAM opened (which is on that terminal).
6. The program is started through the user's login shell, so the profile is read. The
   command's words are passed as arguments, never pasted into shell text. fish (which is no
   sh) is started from `/bin/sh -l`, so /etc/profile counts as well.
7. When it ends, the worker closes the PAM session, and the login screen comes back.

### States

| State | Ends with |
| --- | --- |
| Login screen, no attempt | an attempt; a crash; SIGTERM |
| Attempt: PAM works, or asks | accepted; refused; dropped (another user, cancel, a new sash-greeter) |
| Accepted | a session is named; dropped |
| Leaving: the login screen goes | gone (after 5 s it is told to, then killed) |
| Session | its end; SIGTERM |
| Waiting to start the login screen again | time, and its terminal being in front |

- The login screen crashes, or shows nothing for 20 s: a text console again, then a new one
  after 0.5, 1, 2, 4, 10 and 30 s, and only while its terminal is in front. After the
  seventh in a row sash-dm gives up: a text console with a note, exit code 1, and systemd
  starts the plain text login there (`OnFailure=getty@tty1.service`). One that shows nothing
  counts twice. So: about a minute when it fails at once (no monitor found), about 3 when it
  hangs. In a row means whatever time they take; one that ran for 2 minutes starts the count
  over, and so does a session. The other consoles are never touched, and `sudo systemctl
  start sash-dm` from one of them tries again.
- "Shows nothing" is known from its hello, which sash-greeter sends only when sash-wm says
  its first picture is on the screen. Behind another console, where nothing can be shown,
  the 20 s do not count.
- A session that does not start, or ends with an error within 10 s: the next login screen
  says "That session didn't start. Try again."
- SIGTERM, in any state: the attempt is dropped; the session's program is asked to end and
  killed after 8 s; PAM sessions are closed; the terminal is a text console; exit code 0.
  13 s at worst; systemd waits 30.
- sash-dm itself dies: the kernel tells its workers to end, which closes the session, and
  systemd starts sash-dm again after 10 s (at most 5 times in 5 minutes): a session has 8 s
  to end, and before that the display is still taken. Until then the terminal is a plain
  text one.
- An update changed the format between sash-dm and the login screen: sash-dm notices at the
  first message and exits with 75, and systemd starts the installed one.

### The conversation

A socket pair made by sash-dm for each login screen; there is no socket on disk to connect
to. sash-dm starts sash-wm with one end open and its number in `SASH_DM_FD`; sash-wm hands
it to sash-greeter only.

It is of the kind SOCK_SEQPACKET: one packet is one message, never split or joined. A
message is a version byte, a kind byte and its fields. sash-greeter asks (hello, begin with a
user, answer, cancel, start with a session's file name), sash-dm answers each once (success,
denied, failed with words, a prompt with words; to a hello also: the last session did not
start). Caps: 2048 bytes a message, 64 a user name,
511 a password (PAM's own), 512 PAM's words.

sash-wm may start a crashed sash-greeter again on the same socket. Each one starts with a
hello carrying a number of its own. A hello is allowed at any time and drops everything the
last one had going, even a login already accepted; every answer carries the number, so an
answer to the last one is thrown away.

Anything else that is not exactly what may come next ends that login screen: a second
request before the answer, an answer nobody asked for, a start before a login, a message
that does not decode.

### Between the login screen and the desktop

It stays on the same terminal, and no text shows. What can still be seen:

- sash-wm keeps its last picture up until it exits. The kernel then shows the terminal
  itself, which sash-dm has made black, with no cursor. It stays black until the desktop
  draws its first frame: PAM's session modules, the login shell's profile and the
  compositor's start, so roughly the time sash-wm takes to start. No measurement yet.
- The monitor may blink if the desktop uses another resolution or refresh rate than the
  login screen.
- Handing the picture over with no black at all would need the login screen and the desktop
  to share the display device, which the switch to another user's session rules out.

## Threat model

| Who | Could try | What stops it |
| --- | --- | --- |
| The login screen, taken over (it draws pictures other users chose) | Starting a program of its own choosing as a user | It can only name a file. sash-dm takes only a plain `*.desktop` name, opens it without following links, and wants it root's and writable by root only. |
| | Logging in root or a system account | Checked in the worker before PAM: UID 1000 to 59999, a login shell, and the same name before and after PAM. |
| | Guessing passwords fast | One attempt at a time; after three wrong ones the next waits 2, 4, 8, 16, then 30 s, for all users together, also across new login screens, until someone has logged in or 10 minutes passed; at most 20 attempts in 20 s; PAM's own delays and lockout on top. An attempt with an answer is always seen through, so the lockout hears of it. |
| | Confusing sash-dm | Strict decoding (property tests), caps, one state machine; anything odd ends it. |
| | Living on into the user's session | Everything in its login session is killed, then the session is closed, before the user's starts. What its own `systemd --user` runs is ended by systemd about 10 s later, or, if it asked for lingering, before the next login screen. |
| | Coming back later, also after a restart | Any user may ask logind to keep its services running with nobody logged in (lingering), and could leave such services in its home. Before each login screen sash-dm takes the lingering away, stops that user's `systemd --user`, kills what still runs as that user and no other, empties its runtime folder, and empties its home but for the last choices. The home is root's, so nothing new can be left there. |
| | Reading a password typed into it | Nothing: it *is* where the password is typed. That is why it runs as a user of its own, gets no other rights, and starts nothing else. |
| A user of this computer | Reading a password out of sash-dm, a worker or sash-greeter | No core files, not dumpable (so no debugger and no /proc access for others), buffers overwritten after use, never in arguments, the environment or the log. |
| | Getting something of root's into their session | The program starts with nothing open, no root id left (checked), and an environment built from nothing. |
| | Passing their log lines off as sash-dm's | The session's output goes to the journal over a connection made with the user's rights. |
| | Being pulled to, or pulling others to, the login screen | sash-dm changes the terminal in front only at its first start and as a login begins its session. |
| Someone reading the log | Learning who tried what | Fixed texts only: no user names, session names or PAM words. PAM's own modules do log names, as for every login. |

No sandboxing in the service file: `ProtectSystem`, `NoNewPrivileges` and the like are
inherited by everything sash-dm starts, so users could no longer use sudo, for example.

## The files

| In the repository | Installed as |
| --- | --- |
| data/systemd/sash-dm.service | /usr/lib/systemd/system/sash-dm.service |
| data/sysusers.d/sash-dm.conf | /usr/lib/sysusers.d/sash-dm.conf: the user `sash-dm` |
| data/tmpfiles.d/sash-dm.conf | /usr/lib/tmpfiles.d/sash-dm.conf: /var/lib/sash/greeter (1777) and /var/lib/sash/dm (its home: root's, but for the folder with the last choices) |
| data/pam.d/sash-dm | /usr/lib/pam.d/sash-dm: `login`'s rules, four times `include login` |
| data/pam.d/sash-dm-greeter | /usr/lib/pam.d/sash-dm-greeter |

Nothing is written to /etc. Linux-PAM as Arch (1.7.4) and Debian 13 (1.7.0) build it reads
/usr/lib/pam.d after /etc/pam.d, and both ship /etc/pam.d/login, so one file does for both.
To change the rules, copy the file to /etc/pam.d/sash-dm and edit that. Debian 13 needs
`libpam-systemd`, which its desktop installs have.

The keyboard layout, until the chosen user's own is used: /etc/vconsole.conf (`XKBLAYOUT`,
or `KEYMAP` when a keyboard layout has the very same name, such as `dk`), or
/etc/default/keyboard on Debian.

## Trying it by hand

ly stays as it is, and nothing changes at the next start of the computer. sash-dm runs once,
on terminal 8. Claude runs none of this.

1. As yourself, in the repository: `tools/install-sash.sh`. It installs sash-dm and its
   files, makes its user and folders, and enables nothing.
2. Close your work and log out of the desktop. Being logged in to two desktops at once as
   the same person confuses many programs.
3. Press Ctrl+Alt+F3 and log in there, in text. Keep this console: it is the way back.
4. Start it (put your own keyboard layout for `dk`):

   ```
   sudo systemd-run --unit=sash-dm-try --collect -p KillMode=mixed -p TimeoutStopSec=30 \
       -p KeyringMode=shared -E XKB_DEFAULT_LAYOUT=dk /usr/bin/sash-dm --vt 8
   ```

   The login screen comes up on terminal 8. (Not `sudo sash-dm`: inside your own login it
   would get no display, and it refuses.)
5. **To get back at any time:** Ctrl+Alt+F3, then

   ```
   sudo systemctl stop sash-dm-try
   ```

   Ctrl+Alt+F2 is ly, untouched. If the keyboard does nothing at all, hold the power button:
   the computer starts with ly, as always.
6. What happened: `journalctl -b -u sash-dm-try`, and for what ran in the sessions
   `journalctl -b -t sash-dm-session`.

What to try:

- a wrong password, then the right one, with Sash and with Hyprland;
- logging out again: the login screen should come back by itself;
- in the session, `echo $XDG_SESSION_ID $XDG_VTNR; id; loginctl` (a session on seat0, your
  own groups), and that sound, `sudo` and Wi-Fi work;
- Ctrl+Alt+F3 and Ctrl+Alt+F8 back and forth, at the login screen and in the session;
- `sudo systemctl stop sash-dm-try` from terminal 3 while logged in on 8: the session should
  end within a few seconds, and terminal 8 be a plain, empty text console;
- the moment between the login screen and the desktop: black, with no text.

## Switching to it for good

Only after the try went well.

1. **Practise the way back first, while ly still starts.** Do step 3 of "If it fails" once.
   ly still comes up this time, as it does without the change. Log in in text with
   Ctrl+Alt+F3 and type `systemctl is-active graphical.target`. It must say `inactive`: then
   the way back works. If it says `active`, the change in the boot menu did not take: do not
   go on. Restart when you are done.
2. If your shell's profile starts a desktop by itself on terminal 1 (a line such as
   `if [ "$(tty)" = /dev/tty1 ]; then exec ...`), take that out. It would run in the text
   login you may need there. sash-dm's logins have no terminal, but a line that looks at
   `$XDG_VTNR` instead would run in those too.
3. Then:

   ```
   sudo systemctl disable ly@tty2.service
   sudo systemctl enable sash-dm.service
   systemctl get-default
   ```

   The last one should say `graphical.target` (else `sudo systemctl set-default
   graphical.target`). Do not start sash-dm with `--now` from inside your desktop.
4. Restart the computer. When the login screen is there, press Ctrl+Alt+F3, log in in text
   and leave that login open. Then go back (Ctrl+Alt+F1) and log in as usual.

Your keyring is unlocked with the password you log in with, as ly does (owner, 2026-12-23;
data/pam.d/sash-dm, for oo7 or GNOME Keyring). If it does not open, the login goes on and
Sash's keyring dialog asks when something needs it. Not seen working yet: the first real
run shows it.

## If it fails

Mind the password: three wrong ones lock the account for about 10 minutes, on every
console and for `sudo` too. Then wait; more tries do not help.

In this order:

1. **Another console.** Press Ctrl+Alt+F3 and log in, or use the login you left open there.
   Then either try again (a monitor that was off, for example):

   ```
   sudo systemctl start sash-dm
   ```

   or go back to ly:

   ```
   sudo systemctl disable sash-dm.service
   sudo systemctl enable ly@tty2.service
   sudo systemctl reboot
   ```

   What went wrong: `journalctl -b -u sash-dm`.
2. **Black, and Ctrl+Alt+F3 does nothing.** Wait 4 minutes. sash-dm ends a login screen that
   shows nothing after 20 s, tries again, and gives up: after about a minute when it fails
   at once, after about 3 when it hangs. A text login then comes up on terminal 1; go on as
   in 1. If the screen is still black, it is not coming: go to 3.
3. **Start without a login screen.** Restart (hold the power button if nothing else works).
   If no boot menu shows, restart again and hold Space from the start. Pick the usual
   entry, press `e`, go to the end of the line with the kernel's options (it often has
   `root=` or `quiet`) and add, with a space before it:

   ```
   systemd.unit=multi-user.target
   ```

   Start it: Enter in systemd-boot, Ctrl+X or F10 in GRUB; other menus say which key. It
   counts for this one start only. The disk's password is asked for as always, then comes a
   text login. Log in and go back to ly as in 1.
4. **The boot menu does not help either.** Start from a USB stick with a live system and
   open a terminal there.
   If the computer refuses the stick, turn Secure Boot off in the firmware's settings (this
   computer has it on), and on again afterwards.

   ```
   lsblk -f
   ```

   Find your system's partition: `crypto_LUKS` means an encrypted disk (this computer's is),
   else it is the large `xfs`, `ext4` or `btrfs` one. Put its name for `<partition>`, such
   as `nvme0n1p2`.

   Encrypted:

   ```
   sudo cryptsetup open /dev/<partition> root
   sudo mount /dev/mapper/root /mnt
   ```

   Not encrypted:

   ```
   sudo mount /dev/<partition> /mnt
   ```

   Then, for both (the first line shows that it is the right disk; with btrfs the system may
   be in a folder such as /mnt/@, which then goes for /mnt):

   ```
   ls -l /mnt/etc/systemd/system/display-manager.service
   sudo rm /mnt/etc/systemd/system/display-manager.service
   sudo umount /mnt
   sudo reboot
   ```

   That link is all that starts sash-dm. The computer now starts to a text login; go back to
   ly as in 1.

To remove it altogether, once ly is back:

```
sudo rm /usr/bin/sash-dm /usr/lib/systemd/system/sash-dm.service \
    /usr/lib/pam.d/sash-dm /usr/lib/pam.d/sash-dm-greeter \
    /usr/lib/sysusers.d/sash-dm.conf /usr/lib/tmpfiles.d/sash-dm.conf
```

## Tests

`cargo test -p sash-dm`. The state machine and the workers are the real ones; PAM, the
users, the terminal and the programs are made up (src/tests/fake.rs). That it gives up in
time is tested with the real limits on a made-up clock. The user switch's
process setup runs for real as the tests' own user, into itself. No test uses PAM, root, a
terminal, logind, a bus or a home folder.

## What has not been seen working

Written from the manuals and systemd's source, and only the owner's run can show it:

- PAM itself: that the FFI works against the real library with real modules (struct layouts
  and the callback are tested without it), a changed expired password, fingerprint readers;
- the logind sessions: that the greeter's gives sash-wm the display, that the user's gets
  the same terminal right after, that nothing of the first is in the way;
- the terminal's ioctls, and how black the change-over really is;
- the cleaning before each login screen as root, against the real logind and systemd (the
  tests use a made-up /proc and scratch folders);
- how long the login screen's first picture takes on a cold start (20 s allowed);
- the service file on a real start and stop: the order against getty@tty1, `OnFailure`,
  `RestartMode=direct`, 75 and 101;
- the change of user as root (the code that checks it runs in tests only for the refusal);
- anything on Debian 13 beyond libpam's folders.

## Known limits

- One seat, one terminal, one graphical session started by sash-dm at a time. No automatic
  login, no X11 sessions, no remote logins.
- A password passes through kernel socket buffers and PAM modules, which sash-dm cannot
  overwrite, and memory may be swapped out. PAM modules also keep what they need (a keyring
  module).
- What a taken-over login screen started outside its login session (through its own
  `systemd --user`) is ended by systemd about 10 s later, not at once. If it asked for lingering it runs on,
  as the login screen's user, until the next login screen. With cron or at
  installed it could leave a job there: what that runs is killed before the next login
  screen, but the job stays (`/etc/cron.deny` and `/etc/at.deny` with `sash-dm` in them
  prevent it).
- Its home cannot be written, so graphics drivers keep no cache there and the login screen
  may start a little slower.
- A login screen that freezes after its first picture is not noticed: another console, and
  `sudo systemctl restart sash-dm`.
- Nothing proves to you that a login screen is the real one: another user could leave a
  look-alike on their terminal. Restarting is the sure way, as with every display manager
  on Linux.
- `/etc/pam.d/login` changes count for Sash's login screen too.
