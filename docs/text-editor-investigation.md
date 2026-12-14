# Text Editor: investigation (2026-12-14)

The owner asked for a text editor to the design "17 Text editor (Markdown and config)"
(an export of the design tool; kept outside the repository, values below). This is the
report the working rules ask for before a new area: what the design shows, what Sash
has and lacks for it, a proposal, and the questions only the owner can answer. No code.

## What the design shows

Two windows, 1500 x 960, both dark, glass (tint rgba(21, 25, 28, 0.82), blur 55,
saturation 110%), radius 13, outline white 14% (focused) or 8%.

- **The top row**, 55 high, a hairline #2B3238 under it: the window's own close,
  maximize and minimize glyphs (34 x 34 slots, glyphs 15 at 1.6 stroke), then the
  tabs, a "+" button, a gap, and three buttons on the right: Find, the sidebar (shown
  pressed: white 12% and an inner ring white 14%) and a menu (three lines).
  - A tab: 34 high, radius 8, a file glyph 15, the name 13/500, gap 8, padding 0 13;
    the current tab white 12% and text 92%, the others no fill and 62%; an unsaved
    tab shows an accent dot 8 (in a 19 slot) after its name.
  - The "+" and the right buttons: 34 x 34, radius 8, white 8%, glyph 17.
- **The sidebar** (the Markdown window only), 233 wide, padding 5 10 13 13:
  - "Folder" 13/600 at 58%, then a tree of the folder's files and folders: rows 29
    high, radius 8, a chevron 13 (rotated when open), a folder or file glyph 15, the
    name 13/500 at 62%; the open file white 12% and 92%; children indented 16.
  - "Outline" 13/600 at 58% (16 above), then the Markdown headings: rows 29, 13 px,
    a 3 x 15 bar (radius 2) before each, the heading the caret is in 600 at 92% with
    the bar in the accent, the rest 400 at 62%; level 2 indented 13 more.
- **The text**, on #1D2226 with a hairline #2B3238 on its left:
  - JetBrains Mono 14 px, lines 23 high, 16 above the first line.
  - Line numbers: a gutter 55 wide, right-aligned, 16 before the text, 13 px at 58%;
    the caret's line number at 92% and the whole line white 8%.
  - The caret: 2 x 17, the accent.
  - A selection: the accent at 35% (in the TOML window, "#5EC4BE" selected).
- **Highlighting**, Markdown: heading marks (`#`, `##`) and list marks (`-`, `1.`) in
  the accent, headings bold 700; `**` marks at 58% with bold text between; a task box
  `[ ]` in amber #E8B04B, `[x]` in green #7BD389; inline code on white 8% (radius 4,
  padding 1 4) in amber; a link's brackets at 58% with its text in the accent,
  underlined; a fenced code block on white 3.5% across the whole line, its fences at
  58%, and TOML highlighted inside it.
- **Highlighting**, TOML: comments at 58%; `[table]` headers in purple #A78BFA, bold
  700; keys in blue #6EA8FE; strings in green #7BD389; numbers and booleans in amber
  #E8B04B; a colour written as a hex string gets a swatch 11 x 11 before it (radius
  3, ring white 30%).
- **Find** (the Markdown window): a bar floating at the top right of the text (21 from
  the right, 13 from the top), 44 high, radius 13, #22282C, ring white 14%, shadow 0 8
  21 black 35%: a search glyph 15, the query field 170 wide, "2 of 3" at 62%, a
  divider 1 x 21 #2B3238, previous and next (28 x 28, radius 6, chevrons 15) and a
  "Replace" button (28 high, radius 6, white 8%, padding 0 10). Every match on amber
  32% with a ring of amber 60% (radius 3); the current match solid amber with dark
  text #1A1200.
- **The minimap** (the TOML window, without a sidebar): 89 wide on the right, a
  hairline on its left, padding 16 13: each line a bar 2 high (3 apart), as wide as
  the line, white 34%; the lines in view under a band of white 8%.
- **The status bar**, 34 high, a hairline above, padding 0 21, 13 px at 62%, gap 21:
  on the left "Ln 16, Col 58" and "128 words" (or "7 selected"); on the right the
  language ("Markdown", "TOML"), "UTF-8", "LF" and "Spaces: 4".
- Fonts: DM Sans for the chrome (Sash's interface font setting decides it), JetBrains
  Mono for the text. The page also loads Source Serif 4, which nothing uses.
- Not shown: the light theme, the menu's contents, the replace row, an empty window,
  an error, a very long line, a file that is not text.

The sample text is about a `sash.toml`; Sash has no user configuration file (CLAUDE.md,
"Settings and configuration"), so it is only sample content and changes nothing.

## What Sash has and lacks

| Needed | In Sash today |
|---|---|
| A window with tabs, a sidebar, buttons, a status bar | sash-ui (Files has tabs and a sidebar) |
| The clipboard (copy, cut, paste) | sash-ui's transfer.rs (client side, capped) |
| Key repeat for arrows, Backspace and text | sash-ui (owner, 2026-12-14) |
| Text shaping and drawing | sash-text: one line at a time, proportional fonts, glyph cache |
| A multi-line text area: caret, selection, scrolling, undo | none: sash-ui's text field is one line, with the caret always at the end |
| A monospace font | none bundled (Manrope and DM Sans); DejaVu Sans Mono only as a system fallback |
| Opening a file from Files or the launcher | the default-app rules and launching in sash-ui (a .desktop file needed) |
| Highlighting | none |
| Right-to-left paragraphs | runs reordered, no bidi algorithm (known limit since M14; plan.md puts the full algorithm "before the first apps that show user content (Text Editor, Files)") |
| Input methods | none in v1 (known limit); dead keys and compose work |

The new work is mostly one widget: the text area. It is drawn by the app itself, line
by line through sash-text (only the lines in view are shaped), with a caret that moves
by grapheme, a selection, mouse and keyboard, the clipboard, scrolling in both
directions and undo.

## Proposal

- **The crate and the binary** `sash-text-editor`, shown as "Text Editor" (a new crate
  and a new name: both the owner's to approve).
- **Files it opens:** UTF-8 text up to 16 MiB (a constant). A file with NUL bytes or
  that is not UTF-8 is not opened: a message says why (no guessing of other
  encodings). Line endings (LF, CRLF) and a final newline are kept as found; the
  indentation is detected (tabs, or spaces and how many) and shown in the status bar.
- **Saving:** Ctrl+S writes a temporary file beside the original, then renames it over
  the original, keeping the original's mode; a symbolic link is saved through to its
  target. When the file changed on disk since it was opened, saving asks first
  (destructive). Ctrl+Shift+S, "Save as", has no file picker in Sash (known limit,
  as for the wallpaper gallery): a new file gets a name field and is saved in the
  open folder, else in ~/Documents.
- **Editing:** typing, Backspace and Delete, Enter (keeping the line's indentation),
  Tab and Shift+Tab (indent and unindent the selected lines), arrows by character and
  (with Ctrl) by word, Home and End, Page Up and Page Down, Ctrl+Home and Ctrl+End,
  Shift to select, Ctrl+A; the mouse: click, drag, double-click a word, triple-click
  a line, the wheel; copy, cut and paste; undo and redo (Ctrl+Z, Ctrl+Shift+Z),
  typing grouped by word. No word wrap (lines scroll sideways), no multiple carets.
- **Highlighting:** Sash's own small highlighters, no crate: Markdown, TOML, INI-like
  files (.ini, .conf, .desktop, systemd units), JSON and shell scripts; every other
  file is plain text. A line is highlighted from the state at its start, so editing
  re-highlights only from the changed line on. The design's colours become theme
  tokens (`code.keyword` and so on), with light-theme values proposed by Claude.
- **Find and replace:** Ctrl+F opens the bar, Ctrl+H (or "Replace") the replace row
  under it; Enter and Shift+Enter or F3 move between matches; plain text, case
  insensitive unless the query has a capital; "Replace all" can be undone in one step.
- **Untrusted text:** a file's contents and its name are the user's own text, never
  logged or recorded, as in Files. What the editor remembers (the open tabs, the
  sidebar shown) is kept in a 0600 file under ~/.local/state/sash/, never contents.
- **Steps**, a report and a STOP after each:
  - X1: one file per window: the text area, open and save, editing, the clipboard,
    undo, line numbers and the caret's line, highlighting, find and replace, the
    status bar; opened from Files and the launcher.
  - X2: tabs and the "+" button, the folder sidebar and the outline, the minimap, the
    colour swatches, the menu.

## Questions for the owner

1. **The name:** a new crate and binary `sash-text-editor`, shown as "Text Editor"?
2. **How it starts.** (a) An ordinary app with a .desktop file: Files, the launcher's
   recent files and any program open text files with it. It cannot read the settings,
   so it is always dark, with no glass. (b) Like Files and Software: sash-wm starts it
   with their small role (it reads the settings and asks for blur), so it follows the
   appearance and has the glass. Opening a file then needs a new request through
   sash-wm that carries a path. That would be the first string a privileged request
   carries; only the shell and Files could send it. A text file opened by any other
   program would still start an ordinary copy, which looks like (a). Recommended: (b),
   so it looks like Files and Software.
3. **The top row.** The design puts the window buttons and the tabs in one 55-px row
   drawn by the app. Files and Software use Sash's own bar with the tabs inside the
   window (option A). Recommended: option A again, the same as Files, so all three look
   alike. The integrated row would then be a desktop-wide decision for later.
4. **The monospace font:** bundle JetBrains Mono (SIL OFL 1.1, like Manrope and DM
   Sans: the licence beside the font, listed in NOTICE), or use DejaVu Sans Mono from
   the system? Recommended: JetBrains Mono, as designed.
5. **Unsaved changes when a window or tab closes:** (a) ask "Save changes?" with Save,
   Don't save and Cancel; or (b) never ask, and keep the unsaved text as a draft that
   comes back the next time the file is opened. That would store file contents in
   ~/.local/state/sash/, mode 0600. Recommended: (a), since closing then is a
   destructive action and a confirmation fits the rules.
6. **Right-to-left text:** build the full bidi algorithm first, as plan.md says, or
   keep it as a known limit for the editor too? Recommended: a known limit for now.
   Bidi caret movement is a large piece of its own, and files with right-to-left
   paragraphs are rare among Markdown and config files.

## The owner's answers (2026-12-14)

1. Yes: `sash-text-editor`, shown as "Text Editor".
2. (b): started by sash-wm with Files' role; files opened through sash-wm.
3. The top row as the design has it (the app draws its buttons and tabs); the other
   apps' bars change the same way later, not now.
4. JetBrains Mono, bundled.
5. (a): ask "Save changes?".
6. Right-to-left paragraphs stay a known limit for now.
