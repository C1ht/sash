# Lock screen customization: investigation and proposal

Owner, 2026-12-15: "can you add like lockscreen customization? like do so it works
similarly to on an iphone where you can like open a menu (on ios you hold down on the
lockscreen but do so its in settings) where you can add like widgets and change the
wallpaper and save like presets and make more ... a 6x1 grid for placing widgets (one
of the music player widgets is 2x1)".

Nothing is built. This proposes what to build, the settings it needs (the list is
closed: each key below needs the owner's yes), the design values (PROPOSAL until
accepted) and the questions only the owner can answer.

## What exists

- The lock screen (sash-shell, `lockscreen.rs`) draws the clock, the notification
  cards, the media card (377 wide, about 160 high), the avatar, the name and the
  password view, over the desktop wallpaper (the `wallpaper` setting). The media card
  is the only interactive part while locked (previous, play or pause, next).
- Settings is sash-wm's: "key=value" lines in `~/.local/state/sash/settings` (at most
  64 KiB), each key validated by sash-wm, offered to the shell (read) and Settings
  (read and write) through sash_settings_v1. The list of keys is closed.
- Settings (sash-settings) has a wallpaper row with a gallery (~/Pictures,
  ~/Downloads, then the system's pictures) and already depends on sash-shell's
  library, so it can draw the real lock screen, small, as a live preview: the same
  code, so the preview is exactly what the lock shows.

## What iOS does (the parts that carry over)

- A lock screen is a "preset": its wallpaper, its widgets and its clock style; the
  desktop (home screen) wallpaper is paired with it.
- A gallery of presets, swiped through; the current one marked; "+" makes a new one;
  "Customize" opens an editor over a full-size preview; a preset is deleted from the
  gallery.
- In the editor: a press on the widget row opens a sheet of widgets by kind and size;
  a widget is added to the first room, moved by dragging, removed with its minus.

## Proposal

### Where: Settings > Lock screen (a new page)

- The top: the presets as live previews of the real lock screen (16:9 cut of the
  output's shape, about 377 wide), side by side, the current one with the accent ring
  (the focus ring's shape, so it is not colour alone). Under them: "Use", "Customize",
  "New" and "Delete" (Delete with Undo in the page's message line, the existing
  pattern: no confirmation).
- "Customize" opens the editor in the page: one large preview (the page's width) with
  the 6 x 1 grid drawn over it (the empty cells as dashed outlines), and, under it:
  - Wallpaper: the existing gallery (the same tiles and Add tile as Appearance).
  - "Also the desktop wallpaper" (a switch, on by default, iOS's pairing): the preset
    then also sets `wallpaper` when it is used.
  - Widgets: the picker (below), and the placed widgets as a list (name, size,
    "Move left", "Move right", "Remove"): every mouse action has a key (the arrows move
    the selected widget, Delete removes it, Enter on an empty cell opens the picker).
  - Done (back to the gallery). Every change is saved at once (no Save button; Undo in
    the message line for a removed widget).
- The lock screen itself is not editable (the owner: in Settings), and switching
  presets is in Settings only. (A keybind or a press-and-hold on the lock screen could
  come later: a question.)

### The grid

- One row of 6 cells, centred under the clock (iOS's place), 34 under the time.
  Proposed cell 182 x 160 with 13 between cells: a 2 x 1 widget is 377 wide, exactly
  the media card's width today; the row is 1157 wide. Below 1157 + 2 x 34 of width the
  row narrows (cells shrink to fit, never under 144 wide); below that, widgets from
  the right are left out (as the notification cards are on a short screen).
- Widgets are 1 x 1 or 2 x 1 (and a 3 x 1 for the calendar; question 3). A widget
  takes whole cells, never overlapping; the row is left-packed with gaps allowed, so a
  widget stays where it was put. The row is centred on the occupied cells, not on all
  6, so one widget sits in the middle (as on iOS).
- At most 3 widgets per preset (the owner's "three widgets"; question 1).
- Shown in both views (idle and the password view), like the media card now. The
  notification cards stay where they are (in the bottom block); the media card moves
  into the grid as a widget (the default preset has it, so nothing is lost).
- While locked, only the media widget takes input (as today); the others only show.

### Widgets (first set)

Everything local: no new network use (Software's online switch is unrelated). Text
from other programs (titles, device names) is client text, never logged or recorded.

| Widget | Sizes | Shows | Source |
|---|---|---|---|
| Music | 2 x 1 (today's card), 1 x 1 (art, title, play or pause) | what plays | MPRIS, exists |
| Battery | 1 x 1, 2 x 1 (this machine and up to 3 Bluetooth devices) | level rings, charging | UPower over D-Bus (new service, zbus as approved); BlueZ Battery1 (exists) |
| Calendar | 1 x 1 (day and date), 2 x 1 (the month) | the date only | the clock, exists |
| World clock | 1 x 1 (one city), 2 x 1 (two) | other time zones | the C library and /usr/share/zoneinfo; a picker of zones |
| Up next | 2 x 1 | the next alarm or timer | nothing exists: left out |
| Weather | 1 x 1, 2 x 1 | the weather | needs the network and a provider: left out (question 5) |

A machine with no battery shows the Battery widget as unavailable in the picker.

### Presets

- At most 8 presets. A preset is: the lock wallpaper, "also the desktop" on or off,
  and up to 3 widgets (kind, size, first cell, and a world clock's zones). No name
  (iOS has none; nothing typed is stored), so presets are shown by their picture.
- New: a copy of the current preset (iOS starts from a blank one; copying keeps the
  owner's widgets; question 4). The first preset is made from today's state: the
  desktop wallpaper and the music widget in the middle.
- Using a preset changes the lock screen at once (the next lock) and, with "also the
  desktop", the desktop wallpaper (the existing `wallpaper` setting).

### Settings (new keys on the closed list; owner's yes needed)

| Key | Value | Default |
|---|---|---|
| `lock.preset` | the preset in use, 1 to 8 | 1 |
| `lock.preset.1` ... `lock.preset.8` | `wallpaper|desktop|widgets`: an absolute picture path (as `wallpaper`, or empty for the desktop's), `on`/`off`, and up to 3 widgets `kind:size:cell[:zone,zone]` | 1 from today's state; the rest absent |

sash-wm validates each value as it does `wallpaper` (absolute, at most 4096 bytes, no
control characters, an image suffix; known widget kinds and sizes; cells inside the
row and not overlapping; zones only from a fixed list read once from
/usr/share/zoneinfo), refuses anything else, and never opens a path. The shell reads
them; Settings writes them. 8 presets fit easily in the 64 KiB file.

### Design values (all PROPOSAL)

- The grid: 6 cells 182 x 160, 13 apart, 34 under the time; the widgets' glass, radius
  21 and padding as the media card (13 16 8 13); titles 13/600 white 92%, figures
  28/600 white 92% (DM Sans), small text 13/400 white 78%.
- Battery: rings 55 across, stroke 5, the track white 22%, the level white 92%
  (under 20%: #FF453A, with a "Low" label so it is not colour alone), a bolt glyph
  while charging.
- Calendar: the weekday 13/600 in the accent, the day 55/600; the month 7 x 6 days
  13/400, today in a filled circle.
- World clock: the city 13/600, the time 28/600, the offset ("+1 h") 13/400 white 78%.
- Settings' previews 377 wide, radius 13; the current one the accent ring 2 px, 3 off.
- The editor's empty cells: a 1 px dashed outline white 34% on the preview.

## Steps (a report and a STOP after each)

- K1: the presets and the grid: the settings keys in sash-wm (validated, tested), the
  lock screen's grid with the Music widget (2 x 1 and 1 x 1) in it, the Settings page
  (gallery, live previews, editor, wallpaper, use, new, delete with undo), tests
  (goldens of the grid with 1, 2 and 3 widgets at scales 1, 1.5 and 2; every value
  refused that should be; the preview equals the lock screen; keyboard paths).
- K2: Calendar and World clock (no new source).
- K3: Battery (UPower: what it adds, its interface, tests on a private bus).

## Questions for the owner

1. "Three widgets": at most 3 widgets on a lock screen (with 6 cells: e.g. 2 + 2 + 2
   or 2 + 1 + 1), or as many as fit in the 6 cells?
2. The grid's place: under the clock (iOS; proposed), or where the media card is now
   (above the avatar)?
3. Sizes: 1 x 1 and 2 x 1 only, or also 3 x 1 (a wider calendar or music)?
4. A new preset: a copy of the current one (proposed), or empty?
5. Weather needs the network and a provider (a privacy question like Software's):
   leave it out (proposed), or investigate it?
6. Should a preset also hold the clock's style (as iOS: font weight and colour from the
   accent presets)? Proposed: not now.
7. Switching presets only in Settings (proposed), or also a keybind or a press-and-hold
   on the lock screen later?
8. The new settings keys above: yes?

## The owner's answers (2026-12-15)

1. As many widgets as fit in the 6 cells (six 1 x 1, three 2 x 1, 4 + 2, ...).
2. The grid goes where the media card is now (the bottom block, above the hint), not
   under the clock.
3. "A bit of everything": sizes 1 x 1, 2 x 1 and 3 x 1.
4. A new preset starts empty.
5. Weather is added, and it can be turned off completely (its own step, K4, with the
   provider investigated first).
6. The clock's style is not in a preset now; the preset format must allow it later.
7. Presets are switched only in Settings.
8. The keys `lock.preset` and `lock.preset.1` to `lock.preset.8`: yes.
Also: the lock screen no longer shows the account's name, and the avatar moves to the
bottom left corner.

Steps: K1 (the name off and the avatar to the bottom left; the presets and their
keys; the grid in the bottom block with Music at 1 x 1, 2 x 1 and 3 x 1; the Settings
page), K2 (Calendar, World clock), K3 (Battery), K4 (Weather, after its provider is
reported). A report and a STOP after each.
