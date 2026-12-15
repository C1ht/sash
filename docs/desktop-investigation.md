# Desktop icons: investigation (2026-12-15)

The owner asked for icons on the desktop (apps, files, folders) that can be selected by
clicking or by dragging a box, moved on a grid of squircle cells that lights up around
the dragged icon like a flashlight, and turned off in Settings. This is a new area: this
report proposes, nothing is built.

## What exists today

- The wallpaper is a layer surface of sash-shell on the background layer (namespace
  "wallpaper", the whole output, keyboard none; `sash-shell/src/shell.rs`, `start`).
  sash-wm draws nothing of its own there but the theme's page colour.
- sash-files has, as a library, everything a desktop needs for files: listing a folder
  (`listing`), types and icons (`mime`), copy, move, Trash with undo (`ops`), URI lists
  for drag and drop (`uri`), the XDG user folders (`places`, which already reads
  user-dirs.dirs, so `XDG_DESKTOP_DIR` is one line).
- sash-ui has drag and drop both ways (Files uses it; a drag picture since today), the
  launcher's app list and launching with xdg-activation tokens, menus, renaming text
  fields, the squircle-ish rounded shapes (radius rule), and key repeat.
- Background-layer surfaces may take the keyboard on demand (CLAUDE.md, M13b step 3:
  exclusive on bottom or background behaves like on_demand and blocks no keybind).

## Proposal

**Where.** In sash-shell, drawn on the wallpaper's own surface (no second full-screen
buffer: at 5120x1440 that is 29 MB more and a second full-screen upload). Damage-limited:
a hover, a selection or a moved icon redraws only its cells. Keyboard on demand: a
click on the desktop gives it the keyboard; clicking a window takes it back.

**What is shown.** The contents of the desktop folder (`XDG_DESKTOP_DIR`, else
~/Desktop), as on Windows, macOS and Plasma: files and folders are real items there.
"Add to desktop" from the launcher, the dock's menu and Files puts an item in that
folder: a file or folder is copied or linked (Files' choice, as a drag), an app is a
small shortcut file.

**Apps on the desktop (trust).** Any program can write a `.desktop` file into
~/Desktop with any name, icon and command; GNOME and Plasma therefore ask before running
one. Proposal: a desktop shortcut only names an installed app (by its id); a click starts
the installed app's own entry through the normal launch path, never the command written
in the file on the desktop. A `.desktop` file that names no installed app shows as a
plain file (opened in the Text Editor), never run.

**Selecting.** A click selects one item; Ctrl+click adds or removes; Shift+click a
range in grid order; a drag on empty desktop draws a box (accent 12% fill, 1 px accent
edge at 60%, as the snap preview) that selects what it touches; a click on empty
desktop clears. Double-click or Enter opens; Delete moves to the Trash (Ctrl+Z
undoes); F2 renames in place; Ctrl+A selects all; Ctrl+C, Ctrl+X, Ctrl+V as in Files.
A right click gives a menu in the shared menu style: on items Open, Open with, Rename,
Move to Trash, Copy, Cut, Show in Files; on empty desktop New folder, Paste, Arrange,
Open the desktop folder in Files, Wallpaper… (opens Settings > Appearance).

**The grid.** Fixed cells in logical pixels, starting at the top left of the usable
area (inside the dock's zone and the outer gap), filled top to bottom, then left to
right (as Windows and Plasma). New items take the first free cell. Each item remembers
its cell.

**The flashlight.** While an icon (or a selection) is dragged, the grid's cells near
the pointer show as squircles (a superellipse, n = 4, the shape of the app icons),
fading out with distance: full at the cell under the pointer, gone about two and a half
cells away. The cell the icon will land in shows stronger (accent 12%, as the drop
targets in Files). Several icons keep their arrangement relative to the one held.
Dropping on an occupied cell takes the next free one; dropping on a folder moves the
items into it; dropping on Files, the dock's Trash or another app is a normal drag and
drop. Only the drawing moves until the drop; motion is never animated (the CLAUDE.md
rule for pointer-driven changes); the icon glides into its cell at the drop (233 ms).

**Remembered positions.** Positions must be kept across logins. Keeping them means
keeping something that identifies each item: Files' rule is that it never stores
folder contents or names. Options: (a) names in a 0600 file under ~/.local/state/sash/,
never logged; (b) a keyed hash of each name (a random per-user key in the same file), so
the file holds no names; (c) not remembered: arranged by name at every login. Proposal
(b).

**The setting.** One new key on the closed list: `desktop.icons` (on or off), in
Settings > Appearance ("Show items on the desktop"). Off: nothing is drawn or read; the
desktop folder is untouched. Proposed default: on.

**Keyboard reach.** Every mouse action needs a keybind: a chord that gives the desktop
the keyboard (proposed mod+D, to be checked for clashes; no action is added without
asking); from there the arrows move the selection and every key above works.

**Code.** sash-shell uses sash-files' library for listing, types, operations and URIs
(a new dependency between two first-party crates; no new crate and no third-party
crate). The Trash and undo work as in Files.

**Watching the folder.** Files has no folder watching (a known limit). The desktop is
always visible, so it should follow changes (a download landing on ~/Desktop). Options:
inotify through `nix` (already a dependency of sash-wm and sash-files, feature
`inotify`), or reading the folder again every few seconds. Proposal: inotify.

## Not in this step

Several monitors (one desktop on the shell's monitor), icons for drives and the Trash on
the desktop, stacks, widgets, and icon size as a setting (one size; a later question).

## Steps

D1: the folder shown on the grid, selecting (click and box), opening, the menu, the
setting. D2: moving on the grid with the flashlight, drag and drop with Files and apps,
"Add to desktop" from the launcher and dock, remembered positions, watching the folder.
A report and a STOP after each.

## Owner's answers (2026-12-15)

Accepted as proposed: app shortcuts name installed apps only (option above, never the
command in the file); positions kept as keyed hashes of the names (b); `desktop.icons`
on by default, in Settings > Appearance; mod+D gives the desktop the keyboard (checked:
it clashes with nothing; mod+Ctrl+D is the debug default-mode toggle). The owner asked
for the whole feature at once, so D1 and D2 are built together.
