# A lock screen: investigation (2026-12-14)

The third of the remaining Settings pages' milestones (docs/settings-pages-investigation.md;
CLAUDE.md, "The remaining Settings pages"): a lock screen first, then screen off and
sleep. Nothing here is built. Sources: Smithay 0.7.0 (`src/wayland/session_lock/`), the
ext-session-lock-v1 protocol, Linux-PAM 1.7.0 (trixie) and the host's PAM, the polkit
work (docs/polkit-investigation.md), the shell's code.

## What exists

- **The protocol.** ext-session-lock-v1 is on the privileged list since M13a (only clients
  sash-wm starts may see it). Smithay 0.7 has `SessionLockManagerState` and a
  `SessionLockHandler` (lock, unlock, new lock surface per output). Two things Smithay
  leaves to sash-wm, read in its source:
  - A locking client that dies (or destroys the lock while locked) **does not unlock**:
    Smithay posts the protocol error and calls nothing. Good, but the locked state must be
    sash-wm's own, and a new client must be able to take over.
  - `unlock_and_destroy` on a lock that never got `locked` posts `invalid_unlock` and then
    **still calls `unlock()`**. sash-wm must ignore an unlock from a lock it did not
    confirm.
- **The CLAUDE.md rule (M13b):** while locked, every compositor keybind is disabled except
  what logind handles (the VT switch).
- **The shell:** the launcher's footer and quick settings already draw a Lock button, shown
  unavailable ("there is no session lock yet"). sash-shell draws full-screen overlay
  surfaces with a password field (the polkit prompt, P1), restarts with a backoff when it
  exits, and talks to the system bus through zbus.
- **Passwords:** the polkit agent never checks one itself: polkit's own helper runs PAM
  and only answers polkit's requests (a cookie from polkitd), so it cannot unlock a
  screen.

## The parts

### 1. sash-wm: the locked state (step L1)

| Rule | Proposal |
|---|---|
| Who may lock | Only a privileged client (the global is already privileged). One lock at a time; a second `lock` while one is active is refused (`finished`). |
| Confirming | `locked` is sent only after a frame has been presented that shows no window, layer surface, popup, drag icon or cursor image of any client: an opaque fill (the chrome token), then the lock surface once it has a buffer. The protocol requires this; it is what makes "the screen is locked" true and not a race. |
| Drawn while locked | The lock surface for the output, the cursor (sash-wm's arrow; client cursor images are not drawn); nothing else. Fullscreen, notifications, the polkit prompt, the snap preview: not drawn. |
| Input while locked | Keyboard and pointer go to the lock surface only. Every keybind is off except the VT switch (the CLAUDE.md rule; quit, the recovery terminal and the debug hotkey too). Grabs, drags and popups end when the lock starts; the clipboard is offered to nobody (focus is the lock surface's). |
| The locker dies | The session stays locked, drawn as the opaque fill. sash-wm restarts sash-shell as it always does, without the cap while locked (logged), and a new shell sees that the session is locked with no locker and locks again (a new event on sash_shell_v1, version 5, or a read-only key `session.locked`; proposal: the key, no protocol version). A `lock` from a privileged client while locked-without-locker is accepted. |
| Unlocking | Only `unlock_and_destroy` on the lock sash-wm confirmed. Then windows, focus and the layout are as before; one frame. |
| Recorder and log | `lock`, `locked`, `unlock`, `locker_gone`; never surface contents or text. |
| Idle | Unchanged until the power milestone (screen off and sleep come after this). |

### 2. Where the lock screen runs

| Option | For | Against |
|---|---|---|
| **A. In sash-shell** (recommended) | It already draws overlays with a password field, restarts, has the system bus (logind's Lock signal), and owns the Lock buttons. No new binary or name. | PAM modules load into the shell process (pam_unix itself runs the setgid `unix_chkpwd` helper, so no privilege enters the shell); a shell crash while locked leaves the fill until it restarts (handled above). |
| B. A new binary (`sash-lock`) | PAM isolated in a small process; a crash of the dock does not touch it. | A new name (not on the list in CLAUDE.md), one more entry on sash-wm's fixed list of programs, its own restart logic. |

### 3. Checking the password

| Option | For | Against |
|---|---|---|
| **A. PAM, through a small FFI written in sash-shell** (recommended) | The system's own rules apply (pam_unix, faillock, systemd-homed, fingerprint modules where configured); five functions (`pam_start_confdir`, `pam_authenticate`, `pam_setcred`, `pam_end`, `pam_strerror`) and a conversation callback; no crate. | Links libpam (Arch: pam; trixie: libpam0g, build package **libpam0g-dev 1.7.0-5**, a new build dependency to approve). Unsafe FFI, kept to one module. Blocking calls: on a worker thread. |
| A'. PAM through a crate (pam-client or pam) | Less unsafe code. | A new crate and its dependencies to approve; the API needed is small. |
| B. Run `unix_chkpwd` directly | No libpam link. | It is pam_unix's private helper: skips the PAM configuration (faillock, homed, fingerprint, LDAP) and its protocol is not a public interface. No. |
| C. polkit | Already used. | Needs a polkit action file installed and polkitd's cookie flow; its "keep" caching would let a recent authentication unlock. No. |

**The PAM service.** Proposal: the service name `login`, which both systems have and which
swaylock's own file includes (`auth include login`), with only `pam_authenticate` and
`pam_setcred` called (no session, no account changes). A service of Sash's own
(`/etc/pam.d/sash-lock`) needs a file installed as root, which waits for packaging; when
the file is missing PAM falls back to `other`, which is `pam_deny` on Arch: the screen
could never be unlocked. So: `login` now, `sash-lock` with the package.

**Lockout risks, stated plainly.**
- Arch enables pam_faillock: three wrong passwords lock the account for ten minutes by
  default (Debian does not enable it). PAM's own messages are shown, as polkit's are.
- A broken PAM setup means no unlock. The escape is the one every Wayland lock screen has:
  Ctrl+Alt+F<n> to a console, log in, `loginctl unlock-session` (which sash-shell honours
  through logind's Unlock signal) or end the session. Before locking, the shell checks that
  `pam_start` succeeds; if it does not, Lock stays unavailable with the reason.

**The password in memory:** as the polkit prompt: held in the field and the one buffer
passed to PAM, overwritten when sent or cancelled, never logged or recorded; a leak test
types a marker and finds it in no log, recorder bundle or capture.

### 4. What shows (no mockup)

A proposal, its values to go into docs/design.md as PROPOSAL when built: the wallpaper
with the scrim of the polkit prompt over it; the time large and the date under it, centred
in the upper third; the avatar and the user's name; the password field with an Unlock
button; PAM's messages under it; "Caps Lock is on" when it is; nothing else (no
notifications, no window titles, no media: they would show the session's content). No
power buttons (power off while locked is an open question for the owner).

### 5. What locks

- The Lock buttons in the launcher's footer and in quick settings (they exist, shown
  unavailable today).
- A keybind (proposal: **mod+Escape**, which is free; mod+L moves focus). No action is
  added without asking.
- `loginctl lock-session` and other programs asking logind: sash-shell answers the
  session's Lock and Unlock signals on the system bus.
- Sleep: the launcher's Sleep locks first, then suspends; for suspends started elsewhere
  (the lid, `systemctl suspend`), a logind delay inhibitor lets the lock be drawn before
  the machine sleeps (PrepareForSleep). Proposal: always lock before sleep (no setting).
- Idle comes with the power milestone (screen off after `power.screen_off`; lock with it).

### 6. Tests (never the owner's password or PAM setup)

- sash-wm (L1): a test locker client in the harness: nothing but the lock surface is drawn
  after `locked` (a capture with a window's colour absent); `locked` only after that frame;
  keybinds off but the VT switch; input only to the lock surface; the locker killed: still
  locked, the fill drawn, a new lock accepted; an unlock from an unconfirmed lock ignored;
  a second lock refused.
- sash-shell (L2): real libpam with `pam_start_confdir` pointed at a test directory whose
  service uses `pam_permit` or `pam_deny` (and a stand-in for faillock's messages): right
  and wrong answers, the conversation, a module that never answers (timeout), the leak
  test; the UI goldens; logind's Lock and Unlock signals on a test bus.
- The VM, if asked: a throwaway user and password in the guest.

## Proposed steps

- **L1, sash-wm:** the locked state and its rules (section 1), with tests. A report and a
  STOP.
- **L2, the lock screen in sash-shell:** PAM, the screen, the triggers (section 5), the
  Lock buttons made real. A report and a STOP. Built (docs/plan.md, "Session lock,
  L2"); the focus keys went to mod+arrows (owner), not mod+W/A/S/D as proposed below.
- Then idle and power (screen off, sleep), as planned.

## The owner's answers (2026-12-14)

1. In sash-shell (A).
2. Left to Claude: PAM through sash-shell's own small FFI, no crate (five functions and a
   conversation callback; a crate adds more than it saves); libpam0g-dev joins the
   trixie build packages.
3. Left to Claude: the service `login` until packaging installs `/etc/pam.d/sash-lock`.
4. Lock is **mod+L**; the focus keys move (below).
5. Left to Claude: always lock before sleep, no setting.
6. Yes: while locked with the locker gone, the shell is restarted with no cap.
7. Power buttons, but only while the password field shows. After 15 s with no input the
   password field, the power buttons and the rest hide, leaving the clock (the idle
   state of the mockup 18); any key or click shows them again (the key is not typed into
   the field; it only wakes it).

The design: the mockup 18, "Lock screen (idle)" (values in docs/design.md, "LOCK
SCREEN"). It replaces section 4's guess.

### The focus keys (answer 4)

mod+L locks, so the four focus keys move together (one finger position each way):

| Action | Was | Proposed |
|---|---|---|
| Focus left | mod+H | mod+A |
| Focus down | mod+J | mod+S |
| Focus up | mod+K | mod+W |
| Focus right | mod+L | mod+D |
| Lock | none | mod+L |

mod+W, A, S and D are free in every modifier set (mod+Ctrl+D is the debug toggle, another
set). Swap, move and resize stay on H, J, K and L with Shift, Ctrl and Ctrl+Shift (none of
them collides with mod+L alone). Considered and not proposed: focus on mod+arrows (snap
uses them), mod+Alt+H/J/K/L (mod is Alt in nested runs). The chords change with L2, when
mod+L has something to do.

### Open, from the mockup (for the owner)

- **Notifications while locked.** The mockup shows cards per app ("Thunderbird, 2 new
  messages"). Section 4 said nothing of the session shows while locked. Proposal: a card
  per app with the app's name, icon and a count in Sash's words ("2 notifications"), the
  time of the newest; never the summary or body; critical ones the same; none with Do not
  disturb on.
- **The type:** Manrope in place of the mockup's DM Sans.
- **New values:** text shadows on the wallpaper text, and the cards' glass (white 16%,
  blur 21, saturation 140%) beside the panels' glass (82%, 55, 110%): both from the
  mockup, recorded in docs/design.md.
- **The active state** (password field, messages, power buttons): a design of its own,
  or built from the idle state's values and shown for approval.

## Decisions for the owner (answered above)

1. The lock screen in sash-shell (A), or a new binary `sash-lock` (B)?
2. PAM through Sash's own small FFI (no crate; libpam linked, **libpam0g-dev** added to the
   trixie build), or a crate?
3. The PAM service `login` until packaging brings `/etc/pam.d/sash-lock`?
4. A keybind for Lock: mod+Escape?
5. Always lock before sleep, with no setting?
6. While locked with the locker gone, sash-wm restarts the shell with no cap: yes?
7. No power buttons on the lock screen (or: power off and reboot, asking first)?
