<!-- SPDX-License-Identifier: Apache-2.0 -->
# Files: investigation (2026-12-13)

The owner sent mockup 15, "File manager (grid and list)", and asked for the file manager.
CLAUDE.md: a new area is investigated and reported first; a new crate and its name need
the owner's approval. Nothing is built yet. The mockup is not copied into the repository
(its wallpaper's licence is unknown and the page loads fonts from the web); its values
go into docs/design.md when the work starts.

## The owner's answers (2026-12-13)

1. Yes: `sash-files`, shown as "Files". Changed after the answers: it is started by
   sash-wm like Settings, with its own role that may only read the settings and ask
   for blur, because an ordinary client sees neither (the theme and the glass would
   be lost). Question 1 below is kept as asked.
2. A: Sash's bar; tabs and toolbar inside the window.
3. As recommended. sash-wm already grants focus for a token the focused client asks
   for with an input serial (activation.rs, `Origin::Focused`), so this needs no
   change there; the typing guard with Enter is checked by a test.
4. Yes: other drives, mounting and eject through UDisks2 (F3).
5. As suggested: a 0600 state file under ~/.local/state/sash/.
6. Yes: the shared code moves into sash-ui.

## What the mockup shows

Two windows of 1500 x 960, the same app in two states, dark theme only, in the glass of
the other panels (#15191C at 82%, blur 55, radius 13).

- **Top row, 47 high**: the window buttons (close, maximize, minimize; 34 x 34, glyphs
  15 px) drawn by the app, then tabs in the same row (34 high, radius 8; the active tab
  white 12% with a close button of 19 px; the others text only), then a 34 x 34 "+" for
  a new tab.
- **Toolbar, 55 high**, hairline #2B3238 below: back and forward (34 x 34, white 8%),
  the path as breadcrumbs in a field (white 8%, radius 8; parents in the secondary
  token, chevrons, the current folder weight 600), search, the list view and grid view
  buttons (the chosen one white 12% with a 1 px inner outline white 14%), "Compact"
  (a density switch), the details pane button and a menu.
- **Sidebar, 233 wide**: "Favourites" (Home, Documents, Downloads, Pictures, Recent;
  rows 34, icons 17, the selected row white 12%), "Devices" (System and Archive, each
  with a 3 px usage bar in the accent and "212 GB free"; Archive has an eject button of
  21 px), and Trash at the bottom.
- **Content** on #1D2226 with a hairline on its left:
  - **Grid**: "Folders 4" and "Files 12" headings (weight 600, the count secondary),
    cells of at least 134 wide, gap 8, radius 13, padding 13/8/10, icons 64, names on
    at most two lines (13 px, weight 500), the size below in the secondary token.
    Images show a thumbnail (64 x 46, radius 4).
  - **List**: a header (44 high: Name with a sort arrow, Modified 170 wide, Size 90
    wide, right-aligned), rows of 34 (radius 8, icons 21, the name weight 500, the
    date and size secondary).
- **Details pane, 280 wide**, padding 21: a preview of 212 (white 8%, radius 13; a page
  drawing with "1 / 8" for a PDF), the name (17 px, weight 600), the type and size,
  a hairline, rows of facts (Location, Modified, Pages or Dimensions, Permissions,
  Owner "you"), then "Open" (the accent fill, text #0B1F1E, weight 600) and a 34 x 34
  menu button.
- **Status bar, 34 high**, hairline above: "16 items, 1 selected, 1.2 MB" and "Ctrl or
  Shift click to select more".

## What Sash already has

- sash-ui: the glass window, text fields, buttons, icons (the freedesktop icon theme
  lookup with Adwaita for folders and file types, SVG through resvg with its limits,
  PNG), scrolling by the wheel, keyboard focus and accessible names, goldens.
- sash-shell: .desktop parsing (`apps`), the default app for a MIME type
  (`recent_files::default_app`, the mimeapps.list rules), recently-used.xbel parsing,
  launching an app cleanly (no shell, clean environment, setsid, reaped). Files needs
  these too; they live in sash-shell's library today.
- JPEG decoding (zune-jpeg) in sash-ui's wallpaper loader, PNG through png.
- Not there: a MIME type from a file name (shared-mime-info), a grid that reflows,
  multi-selection, drag and drop as a *client* (sash-wm serves it; sash-ui has no
  client side), tabs.

## Questions for the owner

1. **The crate and its name.** A new crate `sash-files`, binary `sash-files`, shown as
   "Files" (the names rule: plain names; binaries sash-<role>). It is an ordinary
   unprivileged app: started from the launcher's "Files" button, the dock or its
   .desktop file, never through sash-wm's privileged list.
2. **The top row.** The mockup puts the window buttons and the tabs in one row the app
   draws. Today sash-wm draws a server-side bar on every client that negotiates
   decorations (CLAUDE.md, M11b), and Settings lives under it.
   - **A (recommended to start):** Sash's bar as for Settings, the tabs and toolbar
     inside the window below it. No rule change; 34 px taller than the mockup.
   - **B:** first-party apps draw their own top row (the "option 4" CLAUDE.md records
     for later): a native way for sash-wm to know the window is first-party, then
     client-side decorations for it. A rule change in sash-wm, best done once for
     Settings and Files together.
3. **Focus for apps Files opens.** Only windows with an activation token from
   sash-shell take focus (M19a). A file opened from Files would open unfocused and show
   "needs attention" in the dock. Proposal: Files asks sash-wm for a token through the
   standard xdg-activation protocol, tied to the click or key that opened the file, and
   sash-wm accepts tokens from any client when they come from that client's own recent
   input (what other compositors do). Alternative: keep the rule; files opened from
   Files open unfocused.
4. **Drives (Devices).** "System" (the root file system) needs only statvfs. Other
   drives, their mounting and the eject button need UDisks2 over D-Bus, and today only
   sash-shell and sash-settings may connect to D-Bus. Proposal: Files may connect for
   UDisks2 only, in its own step, after its own short investigation (the same zbus, no
   new crate).
5. **What Files remembers.** Grid or list, Compact, the details pane, the sort. These are
   not settings on the closed list. Proposal: remembered in a small file of mode 0600
   under ~/.local/state/sash/ (like the launcher's recents), never folder contents or
   names. Alternative: forgotten when Files closes.
6. **Shared code.** Move .desktop parsing, the default-app rules and the clean launcher
   from sash-shell into sash-ui's library (no new crate), so sash-shell and Files share
   one copy. Alternative: Files depends on sash-shell's library.

## Proposed steps (a report and a STOP after each)

- **F1, browsing.** The crate, the window (glass, 1500 x 960 or smaller to fit, the
  top row per question 2 without tabs yet), the sidebar (Favourites from the XDG user
  folders, Recent from recently-used.xbel, System with its usage bar, Trash), the
  toolbar (back, forward, breadcrumbs, search that filters the current folder, grid and
  list, Compact, the details pane), the grid and the list (sort by name, date or size),
  the details pane (type from shared-mime-info's globs, size, modified, permissions,
  owner, image dimensions read from the file header), thumbnails for PNG, JPEG and SVG
  (decoded off the UI thread, size and time caps, kept in memory only; PDFs and office
  files show their type icon, so no "Pages" row), opening a file with its default app,
  the status bar, selection with Ctrl and Shift, full keyboard navigation, the light
  theme from the tokens (the mockup is dark only: PROPOSAL values). Tests: goldens of
  both views dark and light at scales 1, 1.5 and 2, folders of hostile names
  (control characters, invalid UTF-8, very long, right-to-left), huge folders, symlink
  loops, unreadable folders; every control named; the VM scenario.
- **F2, file operations.** New folder, rename, copy, cut and paste, move to Trash
  with Undo (no dialog, per the UX rules), restore from Trash, delete for good (the
  only confirmation), the freedesktop Trash spec, drag and drop between Files windows
  and other apps (the client side in sash-ui), progress for long copies.
- **F3, tabs and drives.** Tabs (and question 2's B if chosen), Devices through
  UDisks2 (question 4), eject.

Rules that hold throughout: file names and paths are untrusted text (sash-text's client
text, never logged or recorded); a slow folder never blocks the window; nothing is
written outside the folder being changed and Files' own state file.
