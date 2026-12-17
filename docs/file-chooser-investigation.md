<!-- SPDX-License-Identifier: Apache-2.0 -->

# The file dialog: investigation (2026-12-17)

The owner asked for the system file dialog to look like Files, and chose that Sash
serves the xdg-desktop-portal FileChooser itself, with a dialog built from Files' own
parts. CLAUDE.md: a new area is investigated, reported, then STOP. Nothing is built.
Every design value below that is not in docs/design.md is marked PROPOSAL.

## Sources

- The backend interface: `/usr/share/dbus-1/interfaces/org.freedesktop.impl.portal.FileChooser.xml`
  (host, xdg-desktop-portal 1.22.2). The frontend's option formats:
  `/usr/share/dbus-1/interfaces/org.freedesktop.portal.FileChooser.xml` (version 4).
- Upstream at tag 1.22.2 (read, not installed on the host): `src/file-chooser.c` (what
  the frontend does with options and results), `src/xdp-portal-config.c` (how
  `sash;gtk` is resolved), `doc/window-identifiers.rst`.
- Sash: CLAUDE.md ("Files", "Several windows of an app", "Screenshots, X11 apps and
  screen sharing", "Trust and spawning", "Desktop items", "M19a", "Protocol support");
  sash-shell/src/portal_access.rs and consent.rs (read); portal.rs and screencast.rs
  (grepped for `parent_window`); sash-shell/data/sash.portal and sash-portals.conf;
  sash-wm/src/files.rs, trust.rs (roles), xdg_hints.rs (header), activation.rs (token
  origins), xwayland.rs and focus.rs (grepped); sash-files/src (module list, app.rs's
  methods, listing.rs, uri.rs, ops.rs grepped); sash-ui/src/app.rs (`WindowSpec`,
  windows, popups), apps.rs and controls.rs (grepped); docs/files-investigation.md,
  docs/capture-x11-investigation.md ("Screenshots": the Access and Screenshot backend
  design), docs/trust.md (received descriptors, grepped), docs/design.md ("FILES").

## The interface in short

| Method | Options the backend gets | Results |
|---|---|---|
| OpenFile | accept_label, modal (default yes), multiple, directory, filters `a(sa(us))`, current_filter, choices `a(ssa(ss)s)`, current_folder `ay` | uris `as` (file:// only), choices `a(ss)`, current_filter, writable `b` |
| SaveFile | accept_label, modal, filters, current_filter, choices, current_name `s`, current_folder `ay`, current_file `ay` | uris (exactly one), choices, current_filter |
| SaveFiles | accept_label, modal, choices, current_folder, files `aay` | uris (one per name, in order; names may be changed to avoid clashes), choices |

Every call also has `handle` (the Request object; the frontend calls Close on it),
`app_id`, `parent_window` and `title`. Response codes: 0 success, 1 cancelled,
2 other (as portal_access.rs already uses).

What the frontend does (file-chooser.c, 1.22.2), which sets what the backend must and
must not do:

- It checks the options before the backend sees them: `filters` (non-empty names, type
  0 glob or 1 MIME, non-empty strings), `current_filter` (must equal one of the filters
  when the list is non-empty), `choices` (non-empty ids and labels; a boolean choice is
  "", "true" or "false"), SaveFiles' `files` (valid file names). It resolves
  `current_folder` / `current_file` that point into the document store to host paths.
  Globs and MIME strings are only checked for being non-empty: the backend still treats
  all of it as untrusted client text.
- Save requests are refused by the frontend when Lockdown says
  `disable_save_to_disk` (Sash serves Lockdown; nothing to do in the chooser).
- Results: non-file:// URIs are dropped with a warning. For a host (unsandboxed) app
  the URIs pass through unchanged. For a sandboxed (Flatpak) app each URI is
  registered in the document portal (`xdp_register_document`) with the flags WRITABLE
  (cleared only when the backend returns `writable=false`), DIRECTORY (only for
  `directory=true`) and FOR_SAVE (save calls); a URI that fails to register is
  dropped. So the frontend, not the backend, grants the app access.
- **The backend must:** return absolute `file://` URIs of what the user chose
  (normalised; percent-encoded; PROPOSAL, not from the spec: symlinks left as the
  user saw them), exactly one for
  SaveFile, one per name in order for SaveFiles; answer the Close call; return 1 on
  cancel.
- **The backend must not:** register documents, touch the permission store, create,
  open or write the chosen file (the app writes it; FOR_SAVE lets the document portal
  make the entry), or return anything the user did not choose.

`parent_window` (window-identifiers.rst): `wayland:<handle>` is an xdg-foreign handle
(the link is to zxdg v2) to import and set as the dialog's parent; `x11:<XID>` is the
app's X11 window id in hexadecimal; an empty string means no parent. Its purpose is to
let the compositor put the dialog on top of the asking window. Sash's existing
backends ignore it today (`_parent_window` in portal_access.rs and screencast.rs);
their dialogs are full-screen layer overlays, which do not need a parent.

## 1. Which process serves it and draws it

The D-Bus side stays in sash-shell in every option: it already owns
`org.freedesktop.impl.portal.desktop.sash`, and adding FileChooser there is one more
interface next to Access and Screenshot (the same `exported` / Close pattern, the same
`MAX_WAITING` cap). The question is what draws the window.

| | (a) sash-shell draws it | (b) sash-files in a dialog role, started by sash-wm | (c) a new binary |
|---|---|---|---|
| Window | a normal xdg_toplevel from the shell (the shell has only layer surfaces today; sash-ui's `Ctl::create_window` exists but the shell never used it: unverified there) | a normal toplevel, as Files' windows | as (b) |
| Transport of the request | none (in-process) | needed (below) | as (b) |
| Theme and blur | yes (shell role) | yes, if sash-wm starts it with a role | as (b) |
| Least privilege | poor: the most privileged client (layer-shell, the window list, screenshots, the clipboard exception) walks the whole file system and decodes thumbnails of any folder (desktop items already do it, for ~/Desktop only) | good: a role that may read settings and ask for blur, nothing else | good |
| A crash or hang | takes the dock, launcher and lock screen down; sash-wm restarts the shell; every open dialog is lost | only that dialog; the shell answers "other" | as (b) |
| The shell's self-update ("Updating while the session runs") | must wait for open dialogs (a new wait condition) | unaffected | unaffected |
| Code reuse | sash-files' library, already a dependency | sash-files itself, the same binary | sash-files' library |
| Rules to change | none new for the process; X11 parent still needs sash-wm | a new role and a start request in sash-wm | a new binary name (owner) plus (b)'s |

**The transport for (b).** Options and results must cross between sash-shell (holds
the D-Bus call) and the dialog process (started by sash-wm, so it gets a role):

| Way | Notes |
|---|---|
| Strings in Wayland messages, relayed by sash-wm | libwayland caps one message at 4096 bytes (from memory of libwayland's wire buffer; to be checked against 1.23 before relying on it); a real filter list (LibreOffice's open dialog, GIMP's) is far larger, so it would be split into many events; `current_folder` is bytes, maybe not UTF-8; results come back the same way. sash-wm would carry every path in both directions. Most code, most exposure. |
| A socket handed to the child at spawn (recommended) | The shell makes a socket pair and passes one end in a new shell-only request (`start_file_chooser(fd, x11_parent)`); sash-wm spawns the dialog with that descriptor inherited (as it already hands `WAYLAND_SOCKET` to a child) and closes its own copy. sash-wm never reads it, never turns it into a Wayland connection (docs/trust.md's rule on received descriptors holds: it is only passed to a child sash-wm starts from the fixed list). The shell and the dialog then talk directly: a small length-prefixed format of Sash's own with caps, one request in, one answer out. EOF either way ends the call (the dialog closes; the shell answers 2). |
| The dialog on the session bus | Files may use D-Bus for UDisks2 only (CLAUDE.md "Files"); a rule change, and any session-bus client could then try to talk to it. Not recommended. |

**Role.** `Role::Files` is not neutral: in sash-wm/src/files.rs any `Role::Files`
client that binds `sash_files_v1` becomes a relay target and drains waiting folders;
it may send opens to the Text Editor and Gallery and counts toward the 16-copy cap.
A dialog must not receive "open this folder" meant for Files. So (b) needs either a
new `Role::FileChooser` (settings read, blur; no relay protocols; its own cap = the
shell's 8 waiting requests) or a documented "chooser mode never binds those globals".
A new role is clearer and is checked by the existing "every role by name" filters in
trust.rs.

**Trust.** The dialog sees the file system as the user (as Files does). The asking app
learns only the returned URIs, the chosen filter and the choices, never what was
browsed. It needs no privileged protocol to work: xdg-foreign import and
xdg_wm_dialog are open to every client. The role buys the theme, blur and the window
rules below. The app's `title`, `accept_label`, filter names, choice labels and
`current_name` are client text (sash-text's ClientText; never logged or recorded); the
app id too. An app can word its title misleadingly; showing the app's name from its
desktop entry in the dialog would help (PROPOSAL, owner).

**Recommendation: (b)**, the same `/usr/bin/sash-files` binary (no new binary) started
by sash-wm with a new dialog role and a socket from the shell. (c) is the same design
under its own name (a second binary of the sash-files crate, like sash-greeter in
sash-shell), only if the owner wants the dialog visibly separate. (a) is the smallest
but puts a file browser inside the dock's process; not recommended.

## 2. Parenting

| Parent | How | Today |
|---|---|---|
| `wayland:<handle>` | The dialog imports it with zxdg_importer_v2 and calls `set_parent_of` on its toplevel; sash-wm already makes an imported parent a dialog parent (xdg_hints.rs): forced floating, centred over the parent. `modal` (default yes) through xdg_wm_dialog_v1 `set_modal`: focus to the parent goes to the dialog. | sash-wm: built. sash-ui: no importer, no `set_modal`, `WindowSpec` has no parent. Both protocols are in wayland-protocols 0.32.13 (already in Cargo.lock through SCTK, feature `unstable` resolved on): no new crate, but sash-ui would take wayland-protocols as a direct dependency, with the `cargo tree -e features` comparison CLAUDE.md asks for. |
| `x11:<XID>` | A Wayland client cannot name an X11 parent. sash-wm must: the shell passes the XID with the start request; sash-wm parents the dialog role's first toplevel to that X11 window (xwayland.rs already finds a managed window by an X11 window id for transients, `x11_parent`: the same lookup). A privileged path, shell-only. | Not built. |
| empty, a failed import, or the parent closed | No parent: by today's rules the window is not forced floating and would tile in tiled mode. PROPOSAL: windows of the dialog role always float, centred on the output (a sash-wm rule keyed on the role). | Owner question. |

Focus on map: Ctrl+O and Ctrl+S are keystrokes delivered to a client, so the M19a
typing guard (377 ms) could map the dialog unfocused; the spawn plus the D-Bus round
trips may or may not exceed 377 ms. No new rule is needed: a window with a valid
activation token from the shell takes focus when it maps (CLAUDE.md, "Launches and
the typing guard"; activation.rs gives every shell token `Origin::Shell`). PROPOSAL:
the shell asks for a token when the request arrives and sends it over the socket; the
dialog activates with it when it maps. The shell does this only when the asking app's
window is the focused one (it knows from the window list), else the dialog opens
unfocused and shows needs-attention, as any other window.

## 3. The dialog from Files' parts

Layout (PROPOSAL): Files' window under Sash's bar (option A; the title is the app's
`title`), no tabs and no details pane; the toolbar (back, forward, path with typing,
search, grid/list, a hidden-files toggle, New folder); the sidebar; the content; a
footer in place of the status bar. Size 987 x 610, at least 610 x 377 (PROPOSAL).
Footer 55 high (PROPOSAL): left, the filter picker; for Save the name field ("Name");
right, Cancel and the accept button (accent fill; `accept_label` or "Open" / "Save" /
"Select"); choices in a row above the buttons when present.

| Part | Behaviour | Reuse |
|---|---|---|
| Sidebar | Home, Favourites from the GTK bookmarks file, Recent (only while `privacy.recent_files` is on), System and mounted drives; no Trash; no favourite editing (read only, PROPOSAL) | bookmarks.rs, places.rs as is; drives.rs needs UDisks2: mounted drives only, or the Files D-Bus rule extended to the role (owner) |
| Grid and list | as Files, single or multiple selection (`multiple`); in folder mode (`directory`) only folders, and the accept button takes the shown folder when nothing is selected | listing.rs, io.rs (worker thread, thumbnails), format.rs, mime.rs as is; the views are `FilesApp` methods (build_toolbar, build_sidebar, build_content, cells, row) in one 3429-line app.rs |
| Path bar | crumbs, typed path (Ctrl+L, `~`, absolute); in Save a typed path with a name fills both | path_bar.rs |
| Search | filters the folder by name | as Files |
| Filters | a picker (never free text), default `current_filter` else the first; a `current_filter` with an empty `filters` list applies unconditionally (spec) and shows as the only entry; folders always shown; globs matched by a small matcher of Sash's own (`*`, `?`, `[...]`, case-sensitive as the spec says); MIME filters through mime.rs with `type/*` | new: the glob matcher and the filter |
| Choices | a checkbox for a boolean choice, a picker for the others; initial value from the call, else the first | sash-ui controls.rs has `Dropdown`; a checkbox control to check (Settings has switches) |
| Save | the name field from `current_name` (or `current_file`'s name), the stem selected; a name with `/` or NUL refused; an existing file asks "Replace <name>?" (the only confirmation: destructive) | new; the red dialog style of Settings |
| SaveFiles | choose a folder; a clashing name becomes "name (2).ext" without asking (PROPOSAL; the spec allows either) | new |
| New folder | in Save and folder mode | ops.rs `new_folder` (the numbered name), app/actions.rs's wrapper |
| Hidden files | a toggle button and Ctrl+H; new for Files too (listing.rs drops dot-files at read); remembered or not: owner | listing.rs change |
| Keyboard | Files' navigation; Enter on a folder enters it, on a file accepts; Escape cancels; Tab order toolbar, sidebar, content, footer; every control named | as Files |
| Not offered | rename, Trash, copy, cut, paste, drag out, the details pane, tabs, opening files with their apps | |

What must be split out: `FilesApp` builds everything in one struct. Two ways:
(i) a `Mode` field (Browse, Open, Save, SaveFiles) that hides the parts above and swaps
the status bar for the footer: least churn, but every Files change must keep the
chooser in mind; (ii) extract the sidebar, toolbar and content builders into
components both use: cleaner, larger, and touches working Files code. PROPOSAL: (i) now,
with tests per mode, (ii) only if it grows.

Results: URIs through uri.rs (it writes and reads percent-encoded local file:// URIs); `writable`: OpenFile returns
nothing (the frontend's default is writable for sandboxed apps), unless the owner wants
a "read only" choice (owner question); `current_filter` echoes the chosen filter.

Caps (constants, PROPOSAL): title 256 glyphs (ClientText); 34 filters of at most 89
patterns, a pattern 256 bytes; 13 choices of at most 34 options; `current_name` 255
bytes; paths 4096 bytes; SaveFiles 1024 names; the whole request 64 KiB on the socket.
Beyond a cap: the call answers 2, logged with no content.

## 4. Recent files and privacy

- Recent shows only while `privacy.recent_files` is on (as Files: never read while
  off). The dialog does not write recently-used.xbel (the app does that if it wants).
- Paths, names, titles, labels, filters and the app id are client text or the user's
  data: never logged, recorded or in debug output (the `Request` type's Debug prints
  only the id, as portal_access.rs does). Nothing about the call is stored; the dialog
  remembers grid or list only if the owner wants (Files' 0600 state file holds no
  folder names).

## 5. Who uses it, and what happens when it fails

| Client | Uses the portal? |
|---|---|
| Flatpak apps | always |
| GTK 3 / GTK 4 apps started by Sash | yes: sash-ui/src/apps.rs sets GTK_USE_PORTAL=1 and GDK_DEBUG=portals |
| GTK apps started from a terminal | no today: neither sash-wm's spawn environment (trust.rs) nor the shell's session environment sets GTK_USE_PORTAL (grep; session_env.rs is being written by another helper) |
| Firefox | honours GTK_USE_PORTAL; its own pref otherwise (unverified) |
| Chromium, Electron | use the portal when FileChooser version 3 or later is present (unverified) |
| Qt, X11 toolkits, apps with their own dialog | keep their own dialog |

Fallback: in xdp-portal-config.c the list `sash;gtk` picks the first backend whose
.portal file is installed and declares the interface; it is not a runtime fallback.
Once sash.portal lists FileChooser, gtk is never asked, even while the shell is
restarting; while the name has no owner the call presumably fails (inferred, not
read in the frontend's code) and the app shows an error or its own fallback (toolkit
dependent, unverified). Keeping `;gtk` costs nothing and covers a system without
sash.portal. FileChooser is added to sash.portal and `sash-portals.conf` only in the
last step, after the dialog works.

## 6. Steps, size and risks

Each step: a report and a STOP. Tests are proposals; none touch the owner's session
bus, home or display (a private bus, a stand-in frontend calling the impl interface,
fixture folders in a temporary directory, no content screenshots of real folders).

- **C1, plumbing.** sash-ui: zxdg_importer_v2, xdg_wm_dialog `set_modal`, a parent in
  `WindowSpec`. sash-wm: the dialog role, `start_file_chooser(fd, x11_parent)`
  (shell-only), the X11 parent, the float rule for parentless dialogs. sash-shell: the FileChooser interface (options parsed with caps), the
  socket format, Close and EOF. sash-files: a minimal Open (list view, Cancel/Open).
  Not in sash.portal yet. Tests: parsing with hostile and oversized options; Close
  mid-dialog; the dialog crashing; the role sees no relay globals; parenting by
  wayland and x11 handles, none, and a parent closing; focus on map after a keystroke;
  nothing from the call in logs or recorder bundles.
- **C2, Open in full.** Sidebar, grid and list, path typing, search, filters, multiple,
  folder mode, choices, hidden files, keyboard. Tests: goldens dark and light at scales
  1, 1.5 and 2; glob and MIME matching (property tests); hostile names; huge folders;
  URIs round-trip through the frontend's rules (file:// only, encoding).
- **C3, Save and SaveFiles, then switch on.** Name field, replace confirmation, new
  folder, `current_name` / `current_folder` / `current_file`, unique names for
  SaveFiles; then FileChooser in sash.portal and `sash-portals.conf`. Tests: replace
  asked only for an existing name; names with `/`; SaveFiles order and renames; a real
  GTK test client on a private bus with the frontend (in the VM, when VM tests resume).

Size (estimate): sash-ui ~300 lines, sash-wm ~400, sash-shell ~600, sash-files
~2000 to 2500, tests ~1500; about 5000 in all, across three steps.

Risks: the Wayland message size limit (avoided by the socket); the shell's token
arriving too late for the map; parentless dialogs tiling; `FilesApp` growing a second
personality; apps that expect the GTK dialog's behaviour (typing a name in Open to
jump; GTK's "type to locate"); no runtime fallback to gtk when the shell is down; the
portal's per-call app id may be empty for host apps (the dialog then shows no app name).

## Questions for the owner

1. **The process:** (b) sash-files started by sash-wm in a dialog role, with a socket
   from the shell (recommended); (a) inside sash-shell; or (c) a second binary.
2. **A new role** `FileChooser` in sash-wm (settings, blur, nothing else), and the new
   shell-only request `start_file_chooser(fd, x11_parent)` in sash_shell_v1 (a new
   version) with sash-wm parenting the dialog to an X11 window.
3. **Window rules:** dialog-role windows with no parent float centred on the output
   (a new rule); focus through the existing shell-token rule, only when the asking
   window is focused (no new rule).
4. **Design values** not in docs/design.md: the window 987 x 610 (at least 610 x 377),
   the footer 55 high and its layout, the hidden-files button, "Replace <name>?";
   whether the dialog shows the asking app's name.
5. **Hidden files:** a toggle in the dialog (and in Files?); remembered in the 0600
   state file or reset each time. No new setting is proposed.
6. **Drives:** mounted drives only, or the dialog role may use UDisks2 to mount like Files.
7. **writable:** return nothing (sandboxed apps get write access, the frontend's
   default), or offer a "read only" choice.
8. **SaveFiles clashes:** unique names without asking (proposed), or ask.
9. **sash-portals.conf:** `org.freedesktop.impl.portal.FileChooser=sash;gtk` (gtk only
   when sash.portal is missing; no runtime fallback) or `sash` alone.

## The owner's answers (2026-12-17)

All nine questions answered as recommended: (1) the Files program in a new dialog-only
role draws the dialog, sash-shell serves the portal; (2) the new role and the shell-only
`start_file_chooser(fd, x11_parent)` request (a new sash_shell_v1 version), sash-wm
parenting the dialog to X11 windows; (3) dialog-role windows with no parent always float,
centred on the output; (4) the proposed values (987 x 610, at least 610 x 377; a 55 px
footer; the hidden-files button; "Replace <name>?") go into docs/design.md as PROPOSAL;
(5) the hidden-files toggle in the dialog only, off each time it opens; (6) mounted drives
only (no UDisks2 in the dialog role); (7) `writable` not returned (the frontend's
default); (8) SaveFiles name clashes get unique names without asking; (9)
`FileChooser=sash;gtk` in sash-portals.conf. Steps C1, C2, C3, a report and a STOP after
each.
