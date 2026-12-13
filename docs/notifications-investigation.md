# Notifications: investigation (B4)

Status: accepted by the owner as proposed (2026-12-12; all eight decisions in
section 9). B4a built (docs/plan.md, "B4a"); B4b (the list in the calendar popover) built
(docs/plan.md, "B4b").

**As built (B4a), where it differs from the text below:** the name is asked
for without replacing another owner (not "replace-existing"); one top-layer
surface per banner, not one for the stack (sash-ui has no input regions); no
appear/go motion (sash-wm animates no layer surface); an app's default action is
an "Open" button, not a click on the banner body (no hidden controls); the
Settings page shows who serves and where Do not disturb is, with no switch (it
is shell state); Settings connects to the session bus for that check; signals
go only to the notification's sender, never to the whole bus (a token lets its
holder take focus); image-data is kept at most 89 x 89. CLAUDE.md, "Wallpapers and D-Bus": notifications get their own
investigation before anything is built.

## 1. What it is

For Do not disturb to mean anything, Sash has to be the session's notification
server: own `org.freedesktop.Notifications` on the session bus, show the banners,
keep a list, and tell apps what the user did. Apps send notifications through
libnotify (`notify-send`), GLib's GNotification, Qt/KDE (KNotification), Electron,
Firefox and Thunderbird; all of them end up on this interface (GNotification and
the notification portal first try their own names, see section 6).

Source: the Desktop Notifications Specification, version 1.3, 18 August 2024
(specifications.freedesktop.org/notification/latest/; protocol, hints, markup and
urgency pages read).

## 2. The protocol (spec 1.3)

| Method or signal | Signature | What Sash does |
|---|---|---|
| `GetCapabilities` | `() -> as` | `body`, `actions`, `icon-static`, `persistence` (proposed; section 4) |
| `Notify` | `(s app_name, u replaces_id, s app_icon, s summary, s body, as actions, a{sv} hints, i expire_timeout) -> u` | shows or replaces a banner; ids start at 1 and are never 0 |
| `CloseNotification` | `(u id)` | closes it, sends `NotificationClosed` reason 3; an unknown id gets an empty error |
| `GetServerInformation` | `() -> (s name, s vendor, s version, s spec_version)` | "Sash", "Sash", the crate version, "1.3" |
| `NotificationClosed` | `(u id, u reason)` | 1 expired, 2 dismissed by the user, 3 closed by the app |
| `ActionInvoked` | `(u id, s action_key)` | the user pressed an action, or the banner itself ("default") |
| `ActivationToken` | `(u id, s token)` | sent just before `ActionInvoked`: an xdg-activation token from the shell |

Hints Sash would read: `urgency` (y: 0 low, 1 normal, 2 critical), `desktop-entry`
(s), `image-data` ((iiibiiay)), `transient` (b), `resident` (b), `category` (s,
only kept, not shown). Ignored: `image-path` and `app_icon` paths or URIs (section
4), `sound-file`, `sound-name`, `suppress-sound`, `x`, `y`, `action-icons`.

Expiry (spec): `expire_timeout` in ms; -1 means "dependent on the notification
server's settings", 0 means never. "Critical notifications should not
automatically expire."

The `ActivationToken` signal fits Sash's focus rule ("only windows the user
started take the pointer placement and focus ... through an xdg-activation token
from sash-shell"): a click on a notification is the user starting something, so
the shell issues a token, sends it, and the app's window may take focus.

## 3. Where it lives

- **sash-shell** owns the name (it is already the dock, the launcher and quick
  settings, and holds Do not disturb). sash-wm never connects (CLAUDE.md);
  Settings does not need the bus for this.
- **Session bus, a first for Sash** (B1 to B3 use the system bus only). sash-wm's
  spawner does not keep `DBUS_SESSION_BUS_ADDRESS`; zbus, libdbus and GDBus then use
  `$XDG_RUNTIME_DIR/bus`, the per-user bus of `dbus-user-session` (present on this
  machine: `/run/user/1000/bus`). Proposal: the .deb depends on `dbus-user-session`
  (trixie), and the spawner keeps the variable unchanged; no new kept variable.
- **The name**: requested at startup with replace-existing and do-not-queue. On this
  machine no notification server runs and none is D-Bus-activatable (no
  `.service` file names `org.freedesktop.Notifications`; checked by name only). On
  a machine where another server (mako, dunst, xfce4-notifyd...) is activatable,
  it could take the name while the shell is restarting; the shell takes it back at
  its next start when the other allows replacement, else Settings says another
  notification server is running (known limit).
- **Threads**: zbus serves the interface on its own executor thread; `Notify`
  checks and caps the request, gives it an id, and hands it to the UI thread
  through a channel and the waker (as B1); it returns at once. Signals go out from
  the UI thread through the same connection.
- **No new crate**: zbus 5.19's object server (`#[zbus::interface]`) is already in
  the tree (the stand-in tests of B1 to B3 use it).

## 4. Untrusted content and limits (proposals)

Everything in a notification comes from any process in the session.

| Item | Proposal |
|---|---|
| `summary`, `body`, `app_name`, action labels | client text (sash-text: UTF-8 repaired, control characters removed, 1024 bytes, 256 glyphs); never logged, recorded or written to disk |
| Markup | `body-markup` and `body-hyperlinks` not advertised: the spec then says markup "will show through as regular text so must be stripped clientside"; Sash shows the text as it is (no parser) |
| Icons | `app_icon` and `desktop-entry` as icon *names* through the existing theme lookup (/usr/share/icons and /usr/share/pixmaps only); `image-data` accepted when its fields agree (8 bits, 3 or 4 channels, rowstride and length match) and it is at most 1024 x 1024, scaled down; file paths and URIs (`image-path`, a path in `app_icon`) are not read, as with every other icon (known limit) |
| Actions | at most 3 shown as buttons, plus "default" (the banner itself); a key of at most 64 bytes, a label of at most 64 bytes |
| Rate | at most 13 notifications per second per sender (its unique bus name); more are answered (an id) but not shown, counted, not logged by content |
| Shown at once | 3 banners; the rest wait their turn |
| Kept | 89 in the list, oldest dropped; memory only, gone when the shell exits |
| `image-data` size | capped before decoding (at most 4 MiB of pixels) |

## 5. Behaviour (proposals)

- **Banners**: a glass card 377 wide (the quick settings width), on the top layer,
  13 from the top and right of the usable area, stacked downwards with 8 between
  them, newest at the top. Contents: the app's icon (21), the app name and the time
  (13/400 secondary), the summary (13/600), the body (13/400, at most two lines,
  section 8), the action buttons (34 high, the existing button style). A close
  button (the 15 px close glyph) on the card. The keyboard: a banner never takes
  the keyboard (keyboard interactivity none); the list (below) is reachable by
  keyboard.
- **Expiry**: -1 is 5 s for low and normal; 0 never; critical never expires (spec).
  The pointer over a banner pauses its time. Leaving: the 144 ms appear/go motion of
  docs/design.md.
- **Do not disturb** (already in quick settings): no banners, except critical
  ones; everything still goes into the list. Today it is shell state and resets
  at login; it is not on the closed settings list (decision 3).
- **Replacing**: `replaces_id` of a notification Sash still has replaces it in
  place (no new banner if it is showing); of one it no longer has, a new one with
  that id is not made: a new id is given (the spec allows either).
- **`transient`**: never kept in the list. **`resident`**: stays after an action
  (otherwise an action closes it, reason 2).
- **Clicks**: the banner body sends "default" when the app offered it; an action
  button sends its key; both send `ActivationToken` first. The close button sends
  `NotificationClosed` reason 2.
- **The list** (where it is shown: decision 2): newest first, grouped by nothing,
  each with its close button; "Clear all".
- **Privacy**: no content in logs, the debug recorder, outline screenshots or
  replay fixtures; the leak test grows to cover a marker in a summary, a body and
  an action label.

## 6. Other names apps try first

- **GNotification** (GLib) uses `org.gtk.Notifications` when that name is owned,
  else `org.freedesktop.Notifications`; Sash does not own the GTK name, so GTK apps
  fall back to the standard one (to be confirmed when built, with a GLib test app).
- **Flatpak apps** go through xdg-desktop-portal's Notification portal; its backend
  forwards to the session's notification server. Not tested here (no Flatpak test
  app is planned).
- **KDE apps** use the standard interface directly.

## 7. Tests (when built)

- A stand-in session bus: a zbus peer-to-peer connection over a socket pair, as in
  B1 to B3, with the shell's interface served on one end and a client on the other:
  `Notify` (new, replace, unknown replace), `CloseNotification` (known, unknown),
  `GetCapabilities`, `GetServerInformation`, the three close reasons, actions with
  `ActivationToken` before `ActionInvoked`.
- Hostile input: huge strings, invalid UTF-8, control and bidi characters,
  mismatched `image-data`, 10 000 notifications in a second from one sender (the
  rate cap; memory bounded), 100 actions.
- Expiry with fake time (-1, 0, a value, critical, paused by the pointer); Do not
  disturb (critical shown, the rest kept).
- Goldens of a banner (dark, light; scales 1, 1.5, 2) with made-up names.
- The leak test with markers in summary, body and action labels.
- A real-process check in the VM: `notify-send` in the guest (libnotify-bin,
  trixie; the owner's approval first) shows a banner in an outline capture.

## 8. What sash-text and sash-ui need

- **Two-line body**: sash-text lays out one line with an ellipsis today. A banner's
  body needs a simple greedy wrap at spaces into at most N lines, the last cut with
  an ellipsis (no hyphenation, no bidi paragraph handling). Small, in sash-text's
  own layout code; the alternative is a one-line body (decision 4).
- **Layer surfaces without the keyboard on the top layer**: sash-ui already makes
  layer surfaces; banners are one surface holding the stack (resized as it grows),
  so there is one input region and one damage path.

## 9. Decisions for the owner

1. **Build order.** B4a: the server, banners, Do not disturb, the Settings
   Notifications page (Do not disturb, and whether another server holds the name).
   B4b: the list. *Proposed.*
2. **Where the list lives** (the mockups draw no notification list):
   - a. a section in the calendar popover, under the month, where the agenda's
     "no calendar connected" line is (no new dock control) — *proposed*;
   - b. a bell in the dock's right zone opening its own popover (a new dock control);
   - c. no list in v1: banners only, a missed banner is gone.
3. **Do not disturb across logins**: keep it shell state (resets at login), or add
   it to the closed settings list (a new setting needs the owner). *Proposed: shell
   state for now.*
4. **Body lines**: two lines through a small wrap in sash-text (*proposed*), or
   one line.
5. **Icons from paths** (`image-path`, file URIs): not read, like every other icon
   (*proposed*), or read with the size caps.
6. **Banner corner**: top right of the usable area (*proposed*), whatever side the
   dock is on.
7. **Constants**: 5 s, 3 banners, 89 kept, 13 per second per sender, 3 actions,
   1024 x 1024 image-data. *Proposed.*
8. **The .deb**: depends on `dbus-user-session`. *Proposed.*
