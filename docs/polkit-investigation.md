# A polkit authentication agent: investigation

CLAUDE.md ("A comprehensive Settings"): the polkit agent is investigated after S3, as a
trust question, report first. No code. Facts below were read from the host (read-only:
files and D-Bus introspection, nothing called) and from polkit's sources at tag 126
(what Debian 13 trixie ships).

## What it is and why Sash needs one

polkit decides whether an unprivileged program may ask a system service for something
(set the time, mount an internal disk, save a Wi-Fi network for every user). When the
rule says `auth_admin` or `auth_self`, polkitd asks the session's *authentication agent*
to show a password prompt. Sash has no agent, so every such request fails today with
NotAuthorized (the Files and Settings code already says so as a known limit).

What a prompt would unlock (defaults read from /usr/share/polkit-1/actions on the host,
polkit 128; trixie's packages ship the same policy files):

| Action | Active session | Used by |
| --- | --- | --- |
| udisks2 filesystem-mount (removable) | yes (no prompt) | Files F3, works today |
| udisks2 filesystem-mount-system, -other-seat | auth_admin_keep | Files: internal disks |
| udisks2 power-off-drive-system, eject-media-system | auth_admin_keep | Files: eject of a system drive |
| timedate1 set-time, set-timezone, set-ntp | auth_admin_keep | a Date and time page (asked earlier) |
| hostname1 set-static-hostname | auth_admin_keep | About: computer name |
| locale1 set-locale | auth_admin_keep | a language page (not planned) |
| NetworkManager settings.modify.system | auth_admin_keep | Wi-Fi saved for every user |
| accounts change-own-password | auth_admin (host) | Users: password (needs accountsservice) |
| accounts user-administration | auth_admin_keep | Users: other accounts |
| login1 power-off, suspend | yes (active) | the launcher, works today |

`auth_admin_keep` remembers a success for about five minutes (polkitd's own rule).

## How an agent works (polkit 126)

1. **Registration.** The agent exports an object implementing
   `org.freedesktop.PolicyKit1.AuthenticationAgent` on the system bus and calls
   `Authority.RegisterAuthenticationAgent((sa{sv}) subject, s locale, s object_path)`
   (introspected on the host; `RegisterAuthenticationAgentWithOptions` also exists). The
   subject is the login session: `("unix-session", {"session-id": <XDG_SESSION_ID>})`.
   One agent per session; a second registration is refused.
2. **A request.** polkitd calls `BeginAuthentication(action_id, message, icon_name,
   details a{ss}, cookie, identities a(sa{sv}))` on the agent. It may also call
   `CancelAuthentication(cookie)`. The method signatures come from polkit's reference
   documentation. I have not read them from the 126 listener source; check them when
   building.
3. **The password never goes to polkitd through the agent.** The agent starts
   `/usr/lib/polkit-1/polkit-agent-helper-1 <username>` (argv holds only the user
   name), and writes the cookie and a newline on its stdin. The helper runs PAM (service
   "polkit-1"), and on success sends the response to polkitd itself over D-Bus. The agent
   only relays the PAM conversation (polkitagentsession.c, polkitagenthelper-pam.c and
   polkitagenthelperprivate.c, tag 126).
4. **The line protocol.**
   - The helper writes `PAM_PROMPT_ECHO_OFF <text>`, `PAM_PROMPT_ECHO_ON <text>`,
     `PAM_ERROR_MSG <text>` or `PAM_TEXT_INFO <text>`. The text is GLib-escaped
     (`g_strescape`), one line each.
   - It ends with `SUCCESS` or `FAILURE`. Any other line is a failure.
   - The agent answers a prompt with the raw response and a newline, so a password can't
     contain a newline.
5. **Two ways to reach the helper.**
   - **Classic:** the binary is setuid root and the agent forks it.
   - **Socket-activated:** `polkit-agent-helper.socket` listens at
     `/run/polkit/agent-helper.socket`, and systemd runs the helper sandboxed as root,
     with no setuid bit. The bit was dropped in polkit 127, per its NEWS.
   - On the host (polkit 128) the helper is **not** setuid, so only the socket works
     there. Debian trixie ships polkitd 126-2. Whether its helper is setuid or the socket
     is enabled must be checked in the trixie container or VM.
   - **Open: the socket's framing.** What the agent sends over the socket (user name,
     cookie, their order and terminators) is not in the three 126 files read. Read it in
     the 127/128 sources before building.

No C library is needed: libpolkit-agent-1 is GLib/GObject, but the agent side is a small
D-Bus object plus the helper's line protocol, both doable with zbus 5.19 (approved) and
std. **No new crate.** (A `zeroize`-style crate for wiping the password is optional; std
can overwrite the buffer by hand.)

## Trust questions and proposals

| Question | Options | Proposal |
| --- | --- | --- |
| Who runs the agent | sash-shell; Settings; a new process | **sash-shell**: always running for the session, already on D-Bus with a thread feeding calloop (the notification server's pattern), already privileged for layer-shell. Settings is not always running. A new binary would need a new name and spawner entry. |
| Where the prompt is drawn | a normal window; a layer surface | **An overlay layer surface with exclusive keyboard**, dimming every output (like a lock screen): no window, popup or fullscreen app draws over the overlay layer, and only clients sash-wm started can make layer surfaces (M13a). |
| Fake prompts | — | A normal app can still draw a window that *looks* like the prompt (every desktop has this problem). Mitigations: the real prompt always covers the whole screen and dims it, which a normal window cannot do over the dock; it says which app asked (the process from polkit's subject, shown as client text). Known limit, documented. |
| Keys while it shows | — | Exclusive keyboard on the overlay layer: no other client gets key events (a Wayland client cannot read keys it is not sent). Window keybinds are already blocked while an exclusive overlay holds the keyboard (M13b). VT switch still works. |
| The password in memory | — | Held only in the text field and the line written to the helper; the buffer is overwritten when sent or cancelled; never logged, never in the debug recorder (the recorder already writes printable keys as "printable"; a test proves the password is in no bundle). sash-ui's text field gains a hidden mode if the Wi-Fi password field's is not reusable. |
| Untrusted text | — | polkitd's `message`, action id, details and identities, and the helper's PAM text, are client text: capped, never logged, shown as sent. |
| Whose password | — | `identities` lists who may authenticate (usually the admins). One: shown; several: a picker; root: shown as "Administrator (root)". Defaults to the current user when listed. |
| Several requests | — | One prompt at a time, the rest queued (at most 8, a proposal); a cancel from polkitd closes or dequeues; Escape and Cancel answer by closing the helper. |
| Wrong password | — | PAM's own messages shown under the field; polkitd decides retries (the agent never retries by itself). |
| Another agent already registered | — | Registration refused: the shell carries on without one; Settings shows "Another program asks for passwords in this session". |
| Session lock later | — | Not part of this step; the lock screen will reuse the overlay-with-exclusive-keyboard pattern. |

## Tests (proposal)

- Never the owner's buses and never a real password. A stand-in Authority and a
  stand-in helper serve over a p2p connection and pipes. The helper path is a
  test-only injection, absent from release builds and proven so by
  tools/check-release.sh.
- Each case gets a test:
  - the line protocol (escapes, unknown lines, EOF, an overlong line);
  - SUCCESS, FAILURE and cancel;
  - a queue of requests, and a refused registration;
  - which identity is offered, and capped client text.
- A leak test: a marker password typed into the prompt is found in no log, recorder
  bundle or screenshot.
- Goldens of the prompt, dark and light, at scales 1, 1.5 and 2.
- The VM, if the owner asks: trixie's helper (setuid or socket) with a throwaway user
  and password inside the guest, e.g. timedatectl set-timezone through Settings.

## Steps (proposal)

1. **P1, the agent and the prompt:** sash-shell registers, relays to the helper (classic
   and socket), draws the overlay prompt. Files' internal-disk mount works.
2. **P2, the pages that need it:** Date and time (time zone, automatic time), the
   computer name on About, Wi-Fi saved for everyone. New page and settings as asked
   earlier (24-hour clock is a new setting).
3. Users and passwords wait for accountsservice (not on a minimal trixie install; its
   own question).

## Decisions for the owner

1. Build an agent at all, in sash-shell, with the prompt as an overlay layer surface
   with exclusive keyboard?
2. Accept the fake-prompt limit with the mitigations above?
3. Support both helper modes (setuid and socket), reading the socket framing from the
   127/128 sources first?
4. The steps P1 and P2 as listed? The Date and time page as a new page, the 24-hour clock
   as a new setting?
5. The VM run with a throwaway user inside the guest for P1 (your note says no VM tests
   until asked)?

Sources: polkit tag 126, src/polkitagent/polkitagentsession.c,
polkitagenthelper-pam.c, polkitagenthelperprivate.c; the polkit-agent-helper(8) man
page; polkit 126 announcement (polkit-devel, January 2025); Debian packages: polkitd
126-2 in trixie; Debian's NEWS for 127 (socket helper without setuid); the host's
/usr/share/polkit-1/actions and D-Bus introspection of org.freedesktop.PolicyKit1.
