<!-- SPDX-License-Identifier: Apache-2.0 -->

# sash-dm: Sash's display manager

The owner's decision of 2026-12-23: Sash's own display manager, from scratch, instead of
greetd (superseding option A of docs/display-manager-investigation.md). What the login
screen shows and remembers is in docs/login-screen.md; what sash-wm does for it is in
docs/trust.md, "The login screen".

On a real computer it has run only by hand (2026-12-23 and 24). Everything below "What has not been seen working" is for the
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
4. sash-greeter exits. For Sash's own desktop, the login screen's sash-wm keeps its last
   picture up while the desktop starts ("The overlap", below). For any
   other session it is told to go, and sash-dm waits until it is gone and its PAM session
   is closed, so the display is free. Either way the session is on a terminal of its own
   ("Which terminal", below). Then whatever still runs as the
   login screen's user is killed and the terminal is hung up ("Between two users of a
   terminal", below).
5. The worker, which has kept the PAM conversation open, takes the user's groups, opens the
   session, and starts the program: a session of its own (setsid), the user's ids for good (checked: there is no way back to root), at home, with an
   environment built from nothing (PAM's, the locale, HOME, USER, LOGNAME, SHELL, PATH),
   every signal at its default, and no open file but /dev/null and the journal. It has no
   controlling terminal: a Wayland compositor gets its display, its input and its terminal
   from logind, by the session PAM opened (which is on that terminal). Only an
   overlapping desktop gets one more open file, its pipe.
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
| Leaving: sash-greeter goes | it hung up: the overlap, or the login screen is told to go and killed 1 s later; it never hung up: told after 5 s, killed 8 s later |
| Overlap: opening | the desktop's program runs; it could not be opened (then the plain way); 7 s |
| Overlap: preparing | the desktop is ready; 3 s; the login screen went |
| Overlap: switched | the desktop shows; 3 s; someone went back to the login screen; the login screen went |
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
- A session that does not start, or ends with an error within 15 s (PROPOSAL): the next login
  screen says "That session didn't start. Try again." The time counts from its program's
  start, and again from when it is brought to the front. This covers the way out that Sash's
  desktop has: it ends itself with exit code 1 if no key would work 8.2 s after it came to
  the front. Nothing starts again by itself: the next session needs a password.
- SIGTERM, in any state: the attempt is dropped; the login screen and the session's program
  are asked to end at once, the program is killed after 8 s; PAM sessions are closed; the
  session's terminal is taken back only once the session is over, whether or not the login
  screen went before it; both terminals are text consoles; exit code 0. Normally that takes a
  second or two. The limits, one after the other: 10 s (PROPOSAL) until every process of
  sash-dm's own is killed, 1 s for the rest of the login screen's user, 7 s to take each of the
  two terminals back, and twice 2 s for a switch: 29 s, and systemd waits 30. It takes that
  long only when PAM hangs, someone holds up both terminals and something refuses both switches.
  If the signal comes while sash-dm is just taking a terminal for a session from someone who
  holds that up, up to about 14 s come on top, and systemd may then kill it: the kernel tells
  its workers to end, as in the next point.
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

### Which terminal

The login screen's terminal (1, or the one `--vt` names) is for login screens only, as long
as sash-dm runs. Every session gets another one, whatever desktop it is and whether or not it
overlaps. The reason: a hang-up (below) does not hold against someone whose session logind
still has. If a program of theirs goes on after they logged out, logind keeps the session as
"closing" and hands them its terminal again when they ask (TakeControl; systemd 257 and 262).
On the login screen's terminal that program could read the next password. Nothing of theirs is
killed for this: tmux and the like survive logging out.

- A session gets the first free terminal of 7 to 12, else of 13 to 62 (PROPOSAL). Never 1 to
  6, where logind starts text logins, nor 63, through which sash-dm asks for switches.
- Free means: nobody has it open, it is not in front, and logind has no session for it, a
  closing one included. The kernel makes a terminal only when it is first used, and of one
  that was never made its answer (VT_DISALLOCATE) is EBUSY, "in use", as long as no text is
  selected in any console: it then compares two empty pointers. So after EBUSY sash-dm looks
  whether the kernel has the terminal at all (`/sys/class/vc/vcs<n>`): one that it has not is
  free. Without this no terminal was ever free after a start of the computer, and no login
  could start a session (the owner's try of 2026-12-24). sash-dm reads that anew each time from the kernel and from
  /run/systemd/sessions, so it forgets nothing when it is started again. If it cannot be
  read, no terminal is free.
- So a terminal that a closing session still has stays out of use until the last program in
  that session has ended. It is hung up before it is used again.
- None is free: no session. The login screen comes back and says that the session didn't
  start; the journal says "no terminal is free for the session", and before that how many were in use
  and how many failed, with the last one's number, step and errno.
- Looking there never waits: only plain files are opened. Up to systemd 257 (Debian 13) a
  pipe lies beside each session's file, and reading that would last as long as the session.
- After the session its terminal is given back, and if it is in front, the login screen's
  comes there. Who went to a third console meanwhile stays there.
- The plain way (no overlap): the login screen ends and is cleaned up, the session's terminal
  comes to the front, and only then is the session opened and its program started. PAM
  checks the password with the login screen's terminal as PAM_TTY, and gets the session's
  before it opens the session. XDG_VTNR is the session's.

### Between two users of a terminal

A program that has a terminal open, or as its controlling terminal, keeps it when its
session ends. It may then switch terminals, refuse a switch, draw, and read the keys. logind
does not take it away: it sets the terminal back to text and gives the device file back to
root, no more (`vt_restore`, systemd 257 and 262). So sash-dm does, as root, between any two
users of a terminal:

1. After the login screen: everything that still runs as the user `sash-dm` is killed, also
   what its own `systemd --user` started. Its whole control group is killed in one step
   (cgroup.kill, which starting ever new programs cannot outrun), then what is left one by
   one. This is only ever done to that user, never to a person's programs: those may belong
   to another session, or be meant to go on.
2. The device file is made root's alone, and the terminal is hung up (TIOCVHANGUP): every
   program that had it loses it.

The login screen's terminal is hung up before and after each login screen, a session's before
and after the session. One that cannot be hung up is not used.

The hang-up runs in a process of its own with 7 s (PROPOSAL): the terminal's last user can
make the kernel hold it up for 5 s. For the same reason sash-dm opens neither terminal while
someone has it: which one is in front comes from /sys/class/tty/tty0/active, and switches are
asked for through terminal 63, which nobody uses.

### The overlap

Sash's own desktop starts while the login screen's last picture still shows, so that there
is no black in between (owner, 2026-12-23). One rule was changed for it: the login screen may
stay open until the desktop's first picture shows. Every other rule stays.

1. The login was accepted and a session named. It overlaps only if the session's root-owned
   file says exactly `/usr/bin/sash-wm --backend drm` and that program is root's alone to
   write. Neither the login screen nor the user has a say in it.
2. sash-greeter ends, and sash-wm shuts the login screen's side of the socket for sending.
   The kernel then refuses anything more from there, whoever has a copy, and sash-dm sees the
   end of it. sash-wm keeps one copy to listen, if its picture is still to fade (5). sash-dm does not take
   the end as proof: it asks the kernel what is in the login screen's session, kills all but
   its worker and that worker's one child (sash-wm), and whatever else runs as the user
   `sash-dm`, and looks again until only those are left (at most 1 s). From here on it reads nothing more from the login screen.
3. sash-dm takes a terminal for the session ("Which terminal") and makes it black. It keeps
   it open, so nothing else gets it, until the session has ended.
4. The user's worker opens the PAM session on that terminal and starts the desktop, with one
   end of a pipe (its number in `SASH_DM_HANDOVER`). sash-dm keeps the other end. The desktop
   may write two bytes: `R`, it is ready to be shown, and `S`, its first picture shows.
   Anything else, a byte too early or too many, or the end of the pipe: sash-dm stops
   listening and goes by the clock.
5. At `R`, or 3 s after the program started: if the login screen still listens, sash-dm
   writes it one byte, `F`, always the same: fade now ("The slide"). It waits until that side
   hangs up, at most 233 ms (PROPOSAL), and never past the 3 s: a desktop that says nothing
   gets its `F` 233 ms before them. Then sash-dm brings the second terminal to the
   front, once. For a moment the display is then nobody's, and any program that may open the
   graphics card could take it. So sash-dm first looks again that sash-wm is all that runs
   as `sash-dm`. If it is not, the login screen is ended first, and the switch waits for
   that, at most 3 s.
6. At `S`, or 3 s after that, the login screen ends: told, killed 1 s later, everything in
   its session killed, the session closed. Its terminal becomes a text console that says
   where the desktop is.
7. When the session ends, sash-dm brings the login screen's terminal back to the front (if
   the session's is in front), gives the second one back, and starts a new login screen from
   a clean state, as always.

| What goes wrong | What happens |
| --- | --- |
| Another program is still in the login screen's session after 1 s | The plain way: the login screen ends first, then the session starts. |
| No terminal is free | No session ("Which terminal"). |
| An older sash-wm that ends by itself with sash-greeter | The plain way. |
| logind made a session on the second terminal, but something after that failed | The login screen again; it says that the session did not start. logind makes no second session for the same process, so there is no other try. |
| The PAM session does not open on the second terminal | Nothing of the user's ran. The login screen ends and the session is opened the plain way, with the same login; nobody types a password again. |
| PAM needs more than 7 s | The login screen ends and the second terminal comes to the front, black, until the desktop draws. |
| The login screen does not fade, or never says that it did | The switch comes 233 ms later than it could, within the 3 s. |
| The login screen crashes, or starts anything | It ends; the desktop comes to the front at once. |
| The desktop says nothing, or nonsense | The two deadlines. One that cannot use the graphics card behind the login screen says `R` only once it is in front, and so waits for the first deadline. |
| The desktop is slower than 3 s in front | The login screen ends first and its picture goes with it: black until the desktop draws. That costs the clean transition and nothing else, also when it happens just as the desktop takes the display: it then starts from a display that is off. |
| The desktop hangs in front before any key works | It ends itself after 8.2 s; the login screen comes back and says so. |
| The desktop ends before it shows | The login screen ends; when it is gone a new one comes and says that the session did not start. |
| Someone goes to another console before the switch, also while the login screen still fades | They stay there. The login screen ends; the desktop is on its own terminal. |
| Someone goes back to the login screen after the switch | It ends at once. |
| The login screen does not let go of the display | Killed at the deadline; then the same switch is asked for once more. |
| SIGTERM | Both sessions are ended and closed, both terminals are given back. |

sash-dm keeps the login screen's terminal open as long as it runs. Otherwise Ctrl+Alt+F1
during a session on terminal 7 would make logind start a text login on terminal 1, which
systemd starts only by stopping sash-dm, and the session with it.

PROPOSAL, all of them (sash-dm/src/daemon.rs, `Limits::REAL`): opening
7 s, ready 3 s (the login screen's fade, 233 ms, is part of it), shown 3 s (together the 13 s
after which the login screen's sash-wm goes by itself), 1 s to end, a look every 10 ms while it lasts.

### The slide

After the password the login screen's picture rises off the top over the desktop, as the lock
screen does when it is unlocked (owner, 2026-12-25). sash-dm only says when to fade and
still passes nothing on. Both sides draw the same picture:

1. Accepted, the login screen stays as it is, "Checking…", its field empty since the
   password was sent and taking nothing any more. Below it,
   unseen, sash-greeter draws the lock screen's clock and picture alone, then ends (at most
   377 ms, PROPOSAL). At sash-dm's `F`, right before the switch, sash-wm fades from the one to
   the other (144 ms) and hangs up. Until 2026-12-25 sash-greeter faded before the desktop was
   even started, and the bare clock stood for all that time.
2. The desktop's sash-wm tells the user's own shell that this is such a login. The shell draws
   the clock and picture itself, from the files the user's shell shares for the login screen
   (`/var/lib/sash/greeter/<uid>/`), with the same code. The first frame has it on top.
3. `S` goes out at that frame, as before, and the login screen's sash-wm ends as before. The
   picture then rises, once every display shows it and the desktop under it is drawn.

It is a picture and no lock: the keyboard and the mouse belong to the desktop, which opens
them once it has risen (at the latest 500 ms after the display is taken). It is gone at the latest 987 ms (PROPOSAL) after it showed; a real lock ends it at
once. If anything about it fails, the desktop just shows. There is none with Animations off,
the plain way, or for another desktop. How it is built: docs/plan.md, "The login screen
rises off the desktop".

### Between the login screen and the desktop

With the overlap the login screen's picture should stay until the desktop's first one is
there. The monitor may still blink when the two use another resolution or refresh rate, and
the picture is black for a moment if the deadline comes before the desktop has taken its
terminal over: until then that is a text console, though an empty one. Not seen on real
hardware yet.

The rest of this part is about the plain way: any other session, and Sash when the overlap
is not possible. The change is from one black terminal to another, and no text shows. What
can still be seen:

- sash-wm keeps its last picture up until it exits. The kernel then shows the terminal
  itself, which sash-dm has made black, with no cursor. It stays black until the desktop
  draws its first frame. Measured on the owner's first logins (2026-12-23), from the login
  screen's process being gone: 21 and 31 ms in sash-dm, then 57 and 50 ms in PAM and
  the login shell, then about 0.6 s of sash-wm starting
  (before the changes below). Nearly all of
  sash-dm's own part seems to be clearing the terminal. Since then the session has a terminal
  of its own, which is cleared and brought to the front before PAM opens the session: about
  the same again, not measured.
- The login screen's sash-wm gives the display up and ends at once: it leaves its graphics
  memory to the kernel instead of taking it apart first.
- The desktop's sash-wm starts the shell first, so it loads while the graphics card is set
  up. With one display its first frame then goes straight onto what the display shows, with
  one modeset, or none if the console runs the desktop's mode already on DisplayPort.
  Several displays, the desktop's mode already running on HDMI, or anything unexpected left
  on the display: turned off first, as before. The log says which way and why ("taking the
  display over").
- That first frame waits for the shell's background and dock, at most half a second, so
  the desktop appears in one step. The background waits for the chosen wallpaper, at most
  377 ms; one that takes longer replaces the default when it is ready. The mouse and
  keyboard work about a third of a second after it; the login screen's work before it
  shows. The session's log has every step with its time ("start-up").
- The monitor may blink if the desktop uses another resolution or refresh rate than the
  login screen.
- Without the overlap the last picture cannot be kept up in between (looked into 2026-12-23; nothing built).
  When the login screen's sash-wm goes, logind puts the terminal back to text, and for
  exactly that change the kernel's console takes the display even from a program that holds
  it (`FB_ACTIVATE_KD_TEXT` in drm_fb_helper.c, Linux 6.12 and 7.3). So sash-dm holding the
  display would not help. It would also be a danger: while anyone holds it, logind cannot
  give it to the session, and the text consoles stay invisible.
- So the monitor may change its mode twice, to the console's and to the desktop's. The
  console's can be made the same with the kernel option `video=`, such as
  `video=HDMI-A-1:3440x1440@100`. Not tried; Sash does not set it. On HDMI
  it gains nothing for now, because the display is then turned off first (above).

## Threat model

| Who | Could try | What stops it |
| --- | --- | --- |
| The login screen, taken over (it draws pictures other users chose) | Starting a program of its own choosing as a user | It can only name a file. sash-dm takes only a plain `*.desktop` name, opens it without following links, and wants it root's and writable by root only. |
| | Logging in root or a system account | Checked in the worker before PAM: UID 1000 to 59999, a login shell, and the same name before and after PAM. |
| | Guessing passwords fast | One attempt at a time; after three wrong ones the next waits 2, 4, 8, 16, then 30 s, for all users together, also across new login screens, until someone has logged in or 10 minutes passed; at most 20 attempts in 20 s; PAM's own delays and lockout on top. An attempt with an answer is always seen through, so the lockout hears of it. |
| | Confusing sash-dm | Strict decoding (property tests), caps, one state machine; anything odd ends it. |
| | Living on into the user's session | Everything in its login session is killed, the session is closed, everything else of its user is killed and its terminal is hung up, before the user's starts. With the overlap: everything but its sash-wm before the user's program starts, and that at most 10 s after (3 + 3, 1 to be killed, and 3 if the switch had to wait for it). |
| | Using the overlap: seeing what is typed into the desktop | Input goes to the terminal in front only: logind takes the devices away from the other session before the switch. If its terminal comes to the front again it is ended at once. The user's session and it have nothing in common: sash-dm passes nothing between them. |
| | Holding the desktop up, or choosing how it starts | It decides nothing: not whether there is an overlap, not the terminal, not when it is over. It can put the switch off by the 233 ms of its fade. Every step has a deadline of sash-dm's own. It could show a false picture while the desktop starts, and read what is typed at it then: 7 + 3 s at most, on the terminal where the password was just typed anyway. |
| | Keeping its terminal, to read the next password or to block switching | Its processes are killed and the terminal is hung up before anyone else uses it. |
| | Taking the display at the switch | Nothing of its user but its sash-wm runs then, and that one does not ask for it (a taken-over one could; it is killed at the deadline). |
| | Coming back later, also after a restart | Any user may ask logind to keep its services running with nobody logged in (lingering), and could leave such services in its home. Before each login screen sash-dm takes the lingering away, stops that user's `systemd --user`, kills what still runs as that user and no other, empties its runtime folder, and empties its home but for the last choices. The home is root's, so nothing new can be left there. |
| | Reading a password typed into it | Nothing: it *is* where the password is typed. That is why it runs as a user of its own, gets no other rights, and starts nothing else. |
| A user of this computer | Reading a password out of sash-dm, a worker or sash-greeter | No core files, not dumpable (so no debugger and no /proc access for others), buffers overwritten after use, never in arguments, the environment or the log. |
| | Getting something of root's into their session | The program starts with nothing open, no root id left (checked), and an environment built from nothing. |
| | Using the overlap from a session (its pipe) | Two bytes, each worth no more than bringing its deadline forward. No way to keep the login screen, to switch more than once, or to another terminal. The pipe is one-way and sash-dm keeps the other end. |
| | Keeping a terminal after logging out | It is hung up. If they get it back from logind it is still only their own old one, which nobody else gets while logind has that session. |
| | Reading what is typed at the login screen, or in someone else's session | Every session is on a terminal of its own, and never on the login screen's. Keys go to the terminal in front only. |
| | Using up the terminals | 56 of them. With something left running in that many sessions, nobody can start another one until a restart, or `sudo loginctl terminate-session` from a text console. |
| | Holding sash-dm up through a terminal of theirs | It opens none that someone has; the hang-up has a limit. |
| | Passing their log lines off as sash-dm's | The session's output goes to the journal over a connection made with the user's rights. |
| | Being pulled to, or pulling others to, the login screen | sash-dm changes the terminal in front only at its first start, as a login begins its session, and when a session ends while its terminal is in front. A user can still do it without sash-dm: see "Known limits". |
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
| data/systemd/sash-slice.conf | /usr/lib/systemd/system/user.slice.d/50-sash.conf and user-.slice.d/50-sash.conf: "Keep the desktop smooth", a little memory kept for login sessions |
| data/systemd/sash-session.conf | /usr/lib/systemd/system/session-.scope.d/50-sash.conf: the same, for each session |
| data/pam.d/sash-dm-greeter | /usr/lib/pam.d/sash-dm-greeter |

Nothing is written to /etc. Linux-PAM as Arch (1.7.4) and Debian 13 (1.7.0) build it reads
/usr/lib/pam.d after /etc/pam.d, and both ship /etc/pam.d/login, so one file does for both.
To change the rules, copy the file to /etc/pam.d/sash-dm and edit that. Debian 13 needs
`libpam-systemd`, which its desktop installs have.

The two "Keep the desktop smooth" files limit and close nothing, and work with any display
manager. After the next login, `systemctl show session-N.scope -p DropInPaths,MemoryMin`
(N from `loginctl`) shows whether they took hold. To undo: remove them and run
`sudo systemctl daemon-reload`.

The keyboard layout, until the chosen user's own is used: /etc/vconsole.conf (`XKBLAYOUT`,
or `KEYMAP` when a keyboard layout has the very same name, such as `dk`), or
/etc/default/keyboard on Debian.

## Trying it by hand

ly stays as it is, and nothing changes at the next start of the computer. sash-dm runs once,
with its login screen on terminal 8. Every desktop, Sash or another, comes up on terminal 7
(or on 9, 10, 11, 12 if that is in use). Claude runs none of this.

1. As yourself, in the repository: `tools/install-sash.sh`. It installs sash-dm and its
   files, makes its user and folders, and enables nothing.
   Then `tools/check-terminals.sh`, once: it must end with "All steps worked."
2. Close your work and log out of the desktop. Being logged in to two desktops at once as
   the same person confuses many programs.
3. Press Ctrl+Alt+F3 and log in there, in text. Keep this console: it is the way back.
4. **First set a safety timer,** there:

   ```
   sudo systemd-run --on-active=10min --unit=sash-dm-try-stop \
       /bin/sh -c 'systemctl stop sash-dm-try; chvt 3'
   ```

   A text console alone is no way back if the login screen or the desktop hangs before it
   takes any input: the keyboard is then switched off for the text consoles, and Ctrl+Alt+F3
   does nothing. Sash's desktop should end itself after 8 s then, but that has never been
   tried, does not cover every hang, and other desktops have nothing like it. After 10 minutes
   (systemd may take up to a minute more) this ends the try and brings terminal 3 to the front,
   with no key pressed. It does so whatever you are doing by then: a session you logged in to
   from sash-dm is ended. When all is well and you want to go on, cancel it:

   ```
   sudo systemctl stop sash-dm-try-stop.timer
   ```

5. Start it (put your own keyboard layout for `dk`):

   ```
   sudo systemd-run --unit=sash-dm-try --collect -p KillMode=mixed -p TimeoutStopSec=30 \
       -p KeyringMode=shared -E XKB_DEFAULT_LAYOUT=dk /usr/bin/sash-dm --vt 8
   ```

   The login screen comes up on terminal 8. (Not `sudo sash-dm`: inside your own login it
   would get no display, and it refuses.)
6. **To get back at any time:** Ctrl+Alt+F3, then

   ```
   sudo systemctl stop sash-dm-try-stop.timer sash-dm-try
   ```

   Both: a timer that is left still runs `chvt 3` later, and pulls you out of whatever you
   are doing then (in ly's desktop too). If it says that one of them is not loaded, that one
   was over already. This works from a black screen too, whether that is on 7, 8 or 9. Ctrl+Alt+F2 is ly,
   untouched. If the keyboard does nothing at all, hold the power button:
   the computer starts with ly, as always.
7. What happened: `journalctl -b -u sash-dm-try`, and for what ran in the sessions
   `journalctl -b -t sash-dm-session`.

What to try:

- a wrong password, then the right one, with Sash and with Hyprland;
- logging out again: the login screen should come back by itself;
- in the session, `echo $XDG_SESSION_ID $XDG_VTNR; id; loginctl` (a session on seat0, your
  own groups), and that sound, `sudo` and Wi-Fi work;
- Ctrl+Alt+F3 and back (Ctrl+Alt+F8 at the login screen, Ctrl+Alt+F7 in a desktop), and the
  same quickly right after the password;
- in Sash and in Hyprland, Ctrl+Alt+F8: a text console that says where the desktop is;
- log out with something left running (`setsid -f sleep 10m` in a terminal of the desktop
  first), and log in again: `echo $XDG_VTNR` should say 9, and `loginctl` show the old session as
  closing until those 10 minutes are over;
- `sudo systemctl stop sash-dm-try` from terminal 3 while logged in on 7: the session should
  end within a few seconds, and terminals 7 and 8 be plain text consoles;
- the moment between the login screen and the desktop: for Sash the login screen's picture
  until the desktop is there, for Hyprland black with no text. The journal says "the session
  starts behind the login screen" and "the session comes to the front" when it went that way.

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
   and leave that login open. Then go back (Ctrl+Alt+F1) and log in as usual. The
   keys, after a visit to another console:

   | Key | What is there |
   | --- | --- |
   | Ctrl+Alt+F1 | the login screen; during a session a text console that says where the session is |
   | Ctrl+Alt+F2 to F6 | text logins |
   | Ctrl+Alt+F7 | your desktop, whichever it is |
   | Ctrl+Alt+F8 to F12 | your desktop instead, if something still runs in an earlier session. Terminal 1 says which |

   Past 12 there is no key: Ctrl+Alt+F3, log in, `sudo chvt 13`.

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

Three kinds. **Before a change to logging in reaches a real computer, run the second.**

1. `cargo test`, below: everything around sash-dm is made up. That is also its limit: the
   made-up host said of every terminal what sash-dm expected, so the tests passed while no
   real login could work.
2. The real thing in a virtual machine (Debian 13; tools/vm/README.md), as root there, with
   made-up people: `tools/vm/login-build.sh`, then `tools/vm/login.py`.
3. `tools/check-terminals.sh`, by the owner, with sudo: the terminals of this computer's own
   kernel. It takes one as a login would, hangs it up, makes it black and gives it back, three
   times, and prints each step. It switches nothing and starts nothing, and takes only a
   terminal from 7 up that nobody has open, that is not in front and that logind has no
   session on, so it can run beside a desktop.

No test reaches the login screen's folder of the computer it runs on. The tests that start the
real sash-shell run it sealed off (sash-wm/src/tests/sealed.rs): nothing can be written but a
scratch folder, there are no buses, no sound, no devices and no network, and /var/lib/sash is a
scratch one, whatever sash-shell was built.

`cargo test -p sash-dm`. The state machine and the workers are the real ones; PAM, the
users, the terminal and the programs are made up (src/tests/fake.rs). That it gives up in
time is tested with the real limits on a made-up clock. The user switch's
process setup runs for real as the tests' own user, into itself. No test uses PAM, root, a
terminal, logind, a bus or a home folder.

## What has not been seen working

Seen in the virtual machine (2026-12-24: Linux 6.12, systemd 257, Debian's PAM, a virtual
graphics card; tools/vm/login.py): PAM with a right and a wrong password; logind's sessions, the
greeter's and the user's beside each other; every step on the terminals; the overlap with
`R` and `S`; several logins, a second person, a program left running; Ctrl+Alt+F keys; SIGTERM,
SIGKILL and the safety timer; the slide (2026-12-25: 0 pixels of the rising picture differ
from the login screen's last one, no black picture, the desktop finished under it); the service from a start of the computer, its giving up and the
text login after it.

What that cannot show, and only the owner's run can:

- this computer's kernel (7.3) and systemd (262): their source was read, and
  tools/check-terminals.sh tries the terminals;
- its graphics driver (NVIDIA above all). That the login screen hands the display to the
  desktop there without a mode change was seen by the owner (5120x1440 at 240 Hz, first frame
  797 ms after the start); the slide on it was not yet. In the
  virtual machine pictures were taken up to 0.3 s apart, so a shorter black moment there would
  have been missed too;
- its monitors: a mode change, several displays, HDMI;
- its PAM modules: Arch's `login` rules, the keyring opening at login, fingerprint readers, a
  changed expired password;
- Hyprland and other desktops, which start the plain way;
- PAM or a terminal's last user holding things up for real: those deadlines ran only against
  the made-up host.

In the virtual machine, once, with the host busy building, the desktop took 4.8 s after
Ctrl+Alt+F7 to open the keyboard again, because drawing without a graphics card held it up. It
was not seen in quiet runs.

## Known limits

- One seat, one graphical session started by sash-dm at a time. No automatic
  login, no X11 sessions, no remote logins.
- A password passes through kernel socket buffers and PAM modules, which sash-dm cannot
  overwrite, and memory may be swapped out. PAM modules also keep what they need (a keyring
  module).
- **Someone who left a program running can still bring their own old terminal to the front**,
  over the login screen or another person's session. sash-dm cannot prevent it, and it is so
  under every display manager. Read in systemd 257 and 262 and Linux 6.12 and 7.3:
  - Asking logind (Activate, ActivateSession): it does not look whether the session is
    closing, and the rules systemd 262 ships let any local user switch without a password.
  - Taking control again (TakeControl): the terminal is theirs, so a program can make it its
    controlling terminal and may then switch to any terminal, and refuse to be switched away
    from its own.
  - A descriptor kept from before does nothing: it was hung up.

  In front, that session counts as active: it can draw and read the keys, so it can show a
  false login screen ("Nothing proves to you", below). It cannot read what is typed anywhere else, nor see or
  take the login screen or another session. Ctrl+Alt+F1 leads back to the real login screen
  unless the program refuses; then only a restart does.
- **A text login on terminal 1 from before sash-dm started** is not sash-dm's session, and
  the same applies to it: after sash-dm gave up, someone logs in there, leaves a program
  running, logs out, and sash-dm is started again. That program could read what is typed at
  the login screen. With other people on the computer, restart it instead. sash-dm looks for
  this when it starts, and the journal then says "logind already has a session on the login
  screen's terminal". It starts all the same; the session may also be an earlier login
  screen's that is just ending.
- Closing sessions use up terminals (above).
- What someone leaves running is behind the three points above. **`KillUserProcesses=yes`** in
  `/etc/systemd/logind.conf` (read when the computer starts) makes logind end everything in a
  session when it is over, and so closes them, but for what a user's own `systemd --user` may
  keep running. The price: tmux, screen, `nohup` and long jobs no longer survive logging
  out, for anyone, unless started with `systemd-run --user --scope` by someone with lingering
  on. That is the owner's choice; sash-dm neither sets it nor needs it.
- If you were at another console when Sash's desktop was ready, and it ends itself later
  because no key works, the login screen comes back without saying that it didn't start.
- If the computer has cron or at, a taken-over login screen could leave a job there: what
  that runs is killed after the login screen and before the next, but the job stays
  (`/etc/cron.deny` and `/etc/at.deny` with `sash-dm` in them prevent it).
- Because what runs as `sash-dm` is killed and not asked, `systemctl --failed` may list
  `user@` with that user's number. It means nothing.
- Its home cannot be written, so graphics drivers keep no cache there and the login screen
  may start a little slower.
- A login screen that freezes after its first picture is not noticed: another console, and
  `sudo systemctl restart sash-dm`.
- Nothing proves to you that a login screen is the real one: another user could leave a
  look-alike on their terminal, and bring it to the front. Restarting is the sure way, as with every display manager
  on Linux.
- `/etc/pam.d/login` changes count for Sash's login screen too.
