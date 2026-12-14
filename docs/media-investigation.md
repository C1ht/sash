# The media card on the lock screen: investigation (2026-12-14)

The owner asked for "a music widget when you listen to something or watch something",
and sent the mockup 18 again with a media card under the notification cards
(~/Downloads/18 Lock screen (idle)-html.zip, `19-lock-screen.dc.html`). Accepted by the owner
("yes on all", 2026-12-14) and built (see "As built" at the end). This file records what the card needs, what it would read and send, and the
questions for the owner.

## What the mockup shows

A third card under the notification cards, the same width (377). Logical px at 1x:

| Part | Value |
|---|---|
| Card | 377 wide, radius 21, padding 13 16 8 13; glass: rgba(21, 25, 28, 0.5) over blur 34 at saturation 140%, inner edge white 14% |
| Art | 55 x 55, radius 13, shadow 0 4 13 black 35%, 13 from the text |
| Title | 17/600, one line, cut with an ellipsis |
| Artist | 13/400, white 78% |
| Top right | the player's app icon, 21 (Spotify in the mockup) |
| Progress row | 13 below; the elapsed and total times 13/400 white 78%, tabular figures, line height 17; between them, 10 apart, a bar 5 high, radius 3, track white 22%, filled part white 92% |
| Controls | 6 below, centred, 21 apart: previous (34 box, glyph 21), play/pause (44 box, glyph 28, pause bars at a 3.4 stroke), next (34 box, glyph 21); white 96%; filled triangles with a 1.8 stroke bar |

Differences from what is built (docs/design.md, "LOCK SCREEN"), for the owner:
- The notification cards' glass in this export is rgba(21, 25, 28, 0.5) over blur 34 with an
  edge of white 14%. docs/design.md has white 16% over blur 21 with an edge of white 20%.
- The scrim is still in the export; the owner removed it (2026-12-14), so it stays out.
- The user name is "alex" (lower case): the account's name as it is, as built.

## Where the data comes from

MPRIS (the Media Player Remote Interfacing Specification, version 2.2) over the session
bus. Every common player speaks it: Spotify, VLC, mpv (with mpv-mpris), Rhythmbox,
Elisa, and Firefox and Chromium for audio and video in web pages ("watch something").

- Players own a name `org.mpris.MediaPlayer2.<name>` with the object
  `/org/mpris/MediaPlayer2`.
- `org.mpris.MediaPlayer2` gives `Identity` (the player's name) and `DesktopEntry`
  (its .desktop id, so the icon comes from the existing app lookup, never from the
  player).
- `org.mpris.MediaPlayer2.Player` gives:
  - `PlaybackStatus`: Playing, Paused or Stopped.
  - `Metadata`: `xesam:title`, `xesam:artist`, `mpris:length` in µs, `mpris:artUrl`.
  - `Position` in µs, `Rate`, and `CanGoPrevious`, `CanGoNext`, `CanPause`, `CanPlay`.
  - The methods `PlayPause`, `Previous` and `Next`.
  - The `Seeked` signal.
- Changes come as `PropertiesChanged` signals, except `Position`. By the spec it is
  never signalled: it is extrapolated from the last reading, `Rate` and `Seeked`.
- Nothing new is needed: sash-shell already has zbus (5.19) on its D-Bus thread. No new
  crate, no new system package.

## What it would do (proposed)

- **Which player:** the one playing. When none plays, the one that played last, while
  it is Paused. None, or Stopped: no card.
- **Elapsed time:** extrapolated in the shell. It is read again on `Seeked`, on a track
  change and when the lock screen shows. The time label redraws once a second while
  something plays and the lock screen is on screen. That is not "idle is 0 frames",
  but nothing is idle while music plays; paused, it is 0.
- **Buttons:** previous, play/pause and next call the player's method. A button the
  player cannot do is drawn as unavailable (the state shape, never only a dimmer
  colour). The bar only shows; it does not seek.
- **Text:** title, artist and player name are client text: never logged or recorded,
  capped like other client text, shown as sent.
- **Art:** only a `file://` URL to a regular file. It is read with a size cap, decoded
  with what sash-ui already has (PNG, and JPEG through zune-jpeg) with the pixel caps
  of notification images, and kept at most 2 x 55 px per side per scale. `http(s)`
  art is never fetched: the shell does no networking. Spotify gives only https art,
  so it would show the fallback: the player's icon on the card's glass, in the 55 box.
- **Tests:** a stand-in player on a private bus (as for notifications), never the
  owner's session bus. Covered: the choice of player, the controls, missing art,
  hostile metadata (huge, invalid, an art path to a device or a directory), the
  card's layout at scales 1, 1.5 and 2, and that no client text reaches logs.

## Questions for the owner

1. **Text while locked.** The card shows the title and the artist on the locked
   screen, so anyone at the screen can read them. Notifications deliberately show no
   text there (an app's name and a count only). Is a song or video title acceptable
   on the lock screen? Recommended: yes, as in the mockup. The other option is to
   show the player's name only.
2. **Controls while locked.** Previous, play/pause and next work without unlocking.
   Recommended: yes, as in the mockup. They reach the player over D-Bus, never as
   input to a window, so they open nothing.
3. **Where.** Only the lock screen? The quick settings rule says "No media card"
   (2026-12-12). Recommended: the lock screen only now; anywhere else is its own
   question.
4. **Art.** Local files only, as proposed, so Spotify shows its icon instead of the
   cover? Fetching https covers would make the shell reach the network.
   Recommended: local files only.
5. **The glass.** Use this export's values for the media card and the notification
   cards (rgba(21, 25, 28, 0.5), blur 34, edge white 14%)? Or keep the built ones for
   the notification cards?
6. **Idle and active views.** The card shows in both views. Recommended: yes. It sits
   in the block above the avatar, so it glides with it like the notification cards.

## As built (2026-12-14)

- sash-shell/src/system/media.rs: one worker thread on the session bus (three match
  rules, each read on its own thread into a bounded queue that never blocks the
  readers; a dropped signal makes the worker read everything again), at most 16
  players, snapshots to the UI at most every 77 ms. Art: `file://` only, opened
  non-blocking and checked as a regular file on the open descriptor, at most 8 MiB and
  1024 px a side, PNG or JPEG told apart by their first bytes, kept at 220 px.
- The card (sash-shell/src/lockscreen.rs) changes in place; another track or player
  rebuilds it, keeping the focus on the same button. Its time moves once a second only
  while the lock screen shows something playing.
- A click on the media card works the card, also in the idle view, and never brings up
  the password view (owner, 2026-12-14); a key or a click elsewhere does.
- Tests: a stand-in player on a private bus (found, followed, paused, sought, called,
  gone; two players; calls only where it can; hostile metadata; a player flooding 3000
  changes wakes the shell at most once per 77 ms); art from a PNG with no extension,
  over the side cap, a FIFO, devices, a directory, text, other hosts and https;
  the card's layout, buttons, time row, short screens and drawing at scales 1, 1.5, 2.
