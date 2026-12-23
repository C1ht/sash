<!-- SPDX-License-Identifier: Apache-2.0 -->

# A login screen (display manager) and power settings: investigation

The owner asked (2026-12-16) for a login screen that works like SDDM and looks like
the lock screen, and for power settings: turn the screen off, lock and sleep after set
times. This report covers both. The login screen is a new area: no code until the
answers come in. The power settings were approved in part on 2026-12-14
(docs/settings-pages-investigation.md); this report lists only the new questions.

## Part 1. The login screen

**Superseded in part (owner, 2026-12-23):** the choice of greetd (option A below). Sash has
its own display manager, sash-dm: docs/sash-dm.md. The rest of this part is kept as history.

### What there is today

- The owner's machine logs in through `ly` 1.4.1, a text-mode display manager, with
  the Hyprland sessions in /usr/share/wayland-sessions. Sash has no session file there
  yet; it starts from a console through tools/stage-c.sh.
- sash-shell checks passwords through its own small PAM FFI (`sash-shell/src/pam.rs`).
  It only authenticates: no `pam_open_session`, no user switch, no logind session. A
  display manager needs all three and must run as root.
- Packaging is paused, so nothing in /usr/bin is root-owned yet.

### What was checked (2026-12-16, a throwaway debian:trixie container)

| | greetd | sddm | lightdm | ly |
|---|---|---|---|---|
| In trixie | 0.10.3-4 | 0.21.0 | 1.32.0 | not packaged |
| Greeter written in | anything (a socket protocol) | QML, so Qt | GTK or Qt (liblightdm) | built in |
| Licence | GPL-3 (daemon only; the greeter only talks to it over a socket) | GPL-2+ | GPL-3 | WTFPL |

greetd in trixie: `/etc/greetd/config.toml` (`[terminal] vt = 7`,
`[default_session] command = ...`, `user = "_greetd"`), the system user `_greetd`
(home /var/lib/greetd, no login shell), `/etc/pam.d/greetd` (includes `login`), and
`greetd.service`. Arch has it in `extra`.

### Options

| | What it is | For | Against |
|---|---|---|---|
| **A. greetd and a Sash greeter (recommended)** | greetd (root) does PAM, the session, logind and the user switch. Sash's greeter runs as `_greetd`, asks for a user and a password, and sends them over greetd's socket (JSON, length-prefixed). | The root-side code is a small, packaged daemon that is used widely. Sash writes no root code. Any compositor can host a greetd greeter, and Sash's lock screen code is reused. | Needs greetd installed. The greeter cannot read anything in the user's home, so it gets no wallpaper or lock preset (see below). |
| B. Sash's own daemon | A Sash program running as root: PAM sessions, setuid, logind, utmp, VTs. | No outside daemon. | The most security-sensitive code in the project, written from nothing; a bug can leave a root shell or lock you out. Not recommended. |
| C. A session file only | `/usr/share/wayland-sessions/sash.desktop`, so `ly` (or SDDM, GDM) lists Sash. | Small; needed in any case. | It is not a Sash login screen, which was what was asked for. |
| SDDM or LightDM themes | | | Qt or GTK: against "never GTK, never Qt". |

### How A would work

- greetd starts `sash-wm --greeter` as `_greetd` on its terminal.
  - In greeter mode sash-wm starts one program: `/usr/bin/sash-greeter`, privileged,
    on the fixed list.
  - It starts no shell, no Settings and no recovery terminal (a terminal running as
    `_greetd` before login is a hole).
  - Every keybind is off except the VT switch, and it writes no state.
  - In release builds the greeter mode also refuses `--exit-after` and the debug
    socket.
- `sash-greeter` draws the lock screen's look: the wallpaper, the clock and the date,
  and the password view with its fade.
  - It also shows the user picker (or a name field), the session picker and the power
    buttons. Sleep, Restart and Power off go through systemctl as today; logind allows
    them for the seat's active session.
  - Notifications, the media card and widgets are left out: there is no user session
    yet.
- The socket conversation:
  1. `create_session` with the user name.
  2. PAM's prompts come back (secret, visible, info, error) and are answered.
  3. `start_session` with the chosen session's command.
  4. The greeter exits, and greetd starts the session as the user.
- greetd's PAM file is used (`login`), so fingerprint readers and faillock work as on
  the console.
- Where the code lives: the lock screen is in sash-shell. Proposed: a second binary,
  `sash-greeter`, in the sash-shell crate (no new crate), sharing the lock screen's
  drawing. It needs no D-Bus, so the shell's D-Bus thread is not started. `sash-greeter`
  is a new name, so it needs your approval.
- User names, passwords and PAM messages are client text: never logged or recorded.
  The password is the existing `Secret` (wiped when dropped).
- The session file (`sash.desktop`, option C) comes with it, so Sash also shows up
  in `ly`.

### Decisions for the owner

1. **Option**: A (recommended), B or C.
2. **Choosing the user**:
   - (a) a list of the people on the machine (accounts with UID 1000 and up and a real
     shell), their pictures from AccountsService on the system bus;
   - (b) a name field.

   The lock screen rule "no account name" stays for the lock screen; a login screen
   has to say whose password it asks for. Recommended: (a), with the last user picked.
3. **Other sessions**: a picker listing /usr/share/wayland-sessions (Sash, Hyprland,
   ...), so you can still get to Hyprland? Recommended: yes, with the last session
   picked.
4. **Background**: the greeter runs as `_greetd` and cannot read your home folder. Two
   choices:
   - (a) a built-in default wallpaper;
   - (b) Settings copies the lock wallpaper to a folder the greeter can read. That
     needs root, so it needs a polkit action.

   Recommended: (a) now, (b) later with packaging.
5. **Installing and testing**: I cannot run any of this: it needs root, a password and
   the real display. Proposed: tests drive the greeter against a fake greetd socket
   (`GREETD_SOCK` set by the test, never a real one). The first real run is yours:
   1. `sudo pacman -S greetd`.
   2. Install the two binaries with `sudo install` into /usr/bin.
   3. Run greetd by hand from a console on a spare terminal:
      `sudo greetd --config <a config in tools/> --vt 8`.
   4. Ctrl+Alt+F-keys bring you back.

   With this, `ly` stays enabled and nothing changes at boot until you switch it
   yourself. I will never enable or disable a login service.

## Part 2. Power settings

### Already approved (owner, 2026-12-14)

- `power.screen_off`: never, 1, 2, 5, 10, 15, 30 min; default 10.
- `power.sleep`: never, 15, 30, 60, 120 min; default never.
- A Power page in Settings.
- Both had to wait for the lock screen, which exists now.

### Checked

- Smithay 0.7 has `idle_notify` (ext-idle-notify-v1, with `set_is_inhibited`) and
  `idle_inhibit` (zwp_idle_inhibit_manager_v1).
- sash-wm has neither. Nothing in sash-wm counts idle time. The shell already locks
  before sleep (logind `PrepareForSleep`).

### Proposed

- **sash-wm keeps the idle clock.** Every real input resets it (key, pointer, button,
  scroll, touch); synthetic and replayed input count only in tests.
  - Screen off: DRM turns the CRTC off (the cable-pull path, with frames, the flip
    watchdog and renderer recovery quiet). The nested backend has nothing to turn off.
  - Any input turns the screen back on, and the input that wakes it never reaches a
    client.
- **Lock after idle**, a new setting `power.lock`: never, 1, 2, 5, 10, 15, 30 min;
  default 5. When it fires, sash-wm sends the existing `lock` event, the same path as
  mod+L.
- **Sleep after idle**: sash-wm sends a new sash_shell_v1 event `sleep` (version 12).
  The shell locks first, as it does today, then runs `/usr/bin/systemctl suspend`.
- **Something playing keeps the screen on**: idle-inhibit, open to every client (the
  existing rule). A visible window's inhibitor stops all three timers. Gallery's video
  and the Text Editor need nothing; Firefox and mpv already use it.
- **ext-idle-notify not offered**: it tells any app when you are away. Nothing Sash
  ships needs it, because sash-wm keeps the clock itself.
- **The Power page**:
  - Rows: "Turn the screen off after", "Lock after", "Sleep after", each a picker.
  - Tests use a fake clock. No debug override of the times.
  - The values go in docs/design.md as PROPOSAL.
- **Left out**: battery and UPower, power profiles, dimming before the screen turns off,
  and different times on battery. None of these was asked for.
- **Testing**: the harness checks the timers, the inhibitor, the wake key and the shell
  events. Turning a real screen off can only be seen on hardware, in a stage C run
  (a checklist added to docs/m9-stage-c.md).

### Decisions for the owner

6. `power.lock` with those choices and default 5 minutes, added to the closed settings
   list?
7. sash-wm owns the idle clock; sleep goes to the shell through sash_shell_v1 version
   12?

## The owner's answers (2026-12-16)

1. Option A: greetd and a Sash greeter (`sash-greeter`, a second binary of the
   sash-shell crate; `sash-wm --greeter`).
2. A list of users with their pictures, the last user picked.
3. A session picker (/usr/share/wayland-sessions), the last session picked.
4-5. Left to Claude, as recommended: a built-in default wallpaper; tests against a fake
   greetd socket, and the first real run is the owner's (greetd started by hand on a
   spare terminal; no login service is enabled or disabled by Claude).
6. `power.lock`: never, 1, 2, 5, 10, 15, 30 min; default 5.
7. Left to Claude, as recommended: sash-wm keeps the idle clock; sleep goes to the shell
   through sash_shell_v1 version 12; idle-inhibit open; ext-idle-notify not offered.
