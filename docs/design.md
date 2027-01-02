SASH DESIGN SPEC (frozen 2026-11-07, from the design canvas)

Scale: Fibonacci 1 2 3 5 8 13 21 34 55 89 144 233 377 610 987 1597.
Radius = min(shorter side x 0.236, 21). Exceptions set by hand: the dock
34 (later 26, and the panels); resizable windows 13. Inner radius = outer radius
minus padding where nested (dock 34, padding 21, icons 13).

Colours, dark: chrome/bar #15191C, unfocused bar #1B2024, page #1D2226,
raised #22282C, card #23292E, hairline #2B3238, text white 92%, secondary
white 62%, accent #5EC4BE, accent tile #163331, text on accent fill
#0B1F1E, close hover #FF453A, overlays white 5/8/12%, window outline white
8% (focused 14%), inactive dim black 14%.
Colours, light: chrome #E5E9EC, unfocused bar #EEF1F3, page #FFFFFF,
raised #F3F5F7, hairline #DCE0E5, text #1B2126, secondary #5A636A, accent
#0B6E6E, accent tile #DCEFEE, text on accent fill #FFFFFF, overlays #1B2126
at 5/8/12%, window outline black 10% (focused 18%), inactive dim black 4%.
Default accent is teal (matches the browser); blue #6EA8FE/#007AFF stays
a preset (dark value from the PANELS swatches; was #0A84FF).

Type: DM Sans, everywhere (owner, 2026-12-26; it was Manrope, and DM Sans only where
a design asked for it), its optical size axis at the text's size. Code and the Text
Editor's text: JetBrains Mono. Greek, Cyrillic, Vietnamese and other characters DM Sans
lacks come from the installed fallback fonts (Noto Sans first). Ramp 13 (secondary, labels, titles), 17 (body, rows),
21 (search, dialog titles), 34 (display). Weights 400/500/600. Section
headers 13/600. Clock 17/500, date 13/400. Terminal 13 on 17.
Figures: DM Sans has proportional ones only (a "1" is 0.34 of the size, a "0" 0.66; no
tabular figures in the font), so where a design says tabular they are not. A value that
changes by itself, with something beside it, has a slot of a fixed width (PROPOSAL): as
wide as its text with every digit a "0", so nothing beside it moves. Where: System
monitor's figures (the graph cards, the figures rows, memory's amounts, the swap, the
drives' and the network's speeds), the time played on the lock screen's media card and in
Gallery's video controls, and the screenshot tool's countdown. Inside such a value the
digits still move a little; a centred clock moves with its own width, as before.

Gaps: outer 13, inner 8 (each interior edge insets 4), everywhere:
tiling, snap zones, maximize. Fullscreen none. Dock margin 13, dock zone
13 + 81 = 94 from the screen edge (at the default icon size; `dock.icon_size` changes
it, `dock.autohide` reserves none); windows start 107 from the screen
edge (zone 94 + outer gap 13), so 13 px from the dock. Every tile is a
fully rounded rectangle with a hairline on all edges (the old corner rule
and the no-border-on-screen-edge rule are removed). Minimum tile 233 x 144.

Window gaps and corners (owner, 2027-01-02): two settings that do not look at each other,
`windows.gaps` and `windows.corners` (the names and "for all displays at once" are PROPOSAL).
Normal is the default and is the 13, 8 and 13 above and below. The sizes are approved to
start with, and judged on the screen later:

| | None | Small | Normal | Large |
|---|---|---|---|---|
| Gaps, outer / inner | 0 / 0 | 8 / 5 | 13 / 8 | 21 / 13 |
| Corners, radius | 0 | 8 | 13 | 21 |

The corners are those of every window but a fullscreen one, floating windows and dialogs too.
With no gaps two outlines touch (2 px together). Where round corners meet with no gap the
wallpaper shows through; nothing is filled in. A press or a drop there counts as the gap's.
The dock and the desktop's icons stay where they are at every value.

Windows: bar 34 (buttons 34, order close, maximize, minimize; glyphs 15 at
2 px; hover square 21, radius 5; title centred, 13/500 focused, 13/400
not; no hairline under the bar). Focus is shown by bar tone (#15191C
focused, #1B2024 not), outline, shadow and inactive dim, never a coloured
outline. Tiled windows have no bar, unless their app fills it ("WINDOW BAR", below, which
also has the buttons' and the app's things).
Outline at fractional scales (PROPOSAL, Scale S1, 2026-12-17): the window outline is
one physical pixel at every scale; where the 1 px (logical) border band is wider than a
pixel (scales 1.5 to 2) the rest of the band is the bar's tone, under the outline;
rounded and square windows alike.
Corners: 13, or as chosen ("Window gaps and corners", above).
Shadows (only on things that float): window unfocused 0 1 2 black 20% +
0 8 21 black 30%; focused 0 1 2 25% + 0 21 55 45%; glass panels 0 1 2 20%
+ 0 21 55 25%. Light theme: 10/14, 12/22, 10/14.

Interaction constants (logical px): resize zone 8 inside the outline,
corner zone 21 x 21; snap edge trigger 8, snap corner trigger 55; no
edge snapping (owner, 2026-12-13: the 13 px edge snap distance is removed;
a dragged window stays where the pointer puts it); visibility rule 55 (a moved window keeps at least 55 px
on the output per axis); keyboard move/resize step 34; cascade 34; minimum
tile 233 x 144. Cursor size: a setting (input group, per user): medium 24
(default), large 36, extra large 48, from the sizes the Adwaita cursor
theme ships (24, 30, 36, 48, 72, 96; nothing below 24); bitmaps are never
scaled; at output scales 1.25 to 2 the next shipped size up is used, so the
apparent size holds.

Motion (owner, 2026-12-10): durations from the Fibonacci scale: 89 ms
for small direct feedback (keyboard move and resize steps, the snap
preview, the launcher closing), 144 ms for things that appear and go
(closing windows, focus cross-fades, the launcher opening, the dock's
indicators, sash-ui's tween, a switch's knob and a segmented control's fill), 233 ms for things that travel (windows
opening, tiling changes, floating and tiled, snap, maximize, restore,
minimize). One curve: ease-out, cubic-bezier(0.2, 0, 0, 1); closing fades
use ease-in on opacity. No springs, no overshoot. Opening grows from 95%;
the launcher rises 13 px. Animations is an effect toggle (default on).

Glass B (chosen): dark tint #15191C at 88%, blur 80, saturation 100%,
edge white 10%, top highlight white 16%, fine monochrome grain, soft
(tune by eye, about 4%). Light tint #F3F5F7 at 90%, same blur (NOT YET
DRAWN, verify). Text on glass 92% (85% minimum); placeholders 62%; no 55%
text on glass. Reduce transparency: opaque chrome colour. A tint below
about 68% fails 4.5:1 over a white wallpaper (my calculation, to be
confirmed by a test). Glass A (82%, blur 55, saturation 110%) was rejected.

Dock: see "DOCK" (design 76), which replaces the lines that were here.
Dock (PROPOSAL, owner 2026-12-16, `dock.autohide`): hiding, it reserves no zone and
sits off its edge; a 1 px strip along the edge brings it back; it hides 377 ms after
the pointer left it (unless a menu, a popover, the launcher or a drag holds it) and
slides across its edge in 233 ms on the motion curve (at once with Animations off).
Position is a setting: bottom, left or right, per monitor.

Launcher: see "LAUNCHER".

Keyboard focus: 2 px accent ring 3 px off the widget.

Icons (STAND-INS, a designer must replace them): ink plate gradient
#1A1D21 to #0D0D0F, inner edge white 10%, top highlight 14%, glyph stroke
8 at 89 px, two tones white 96%/45%, no accent colour. The browser icon
is the logo (white ring on #0D0D0F). Chrome glyphs: Tabler (MIT) at 1.75 px.

Wallpaper: cover-fit, never stretched. The defaults (owner, 2026-12-27) are
folded ribbons of cloth in teal and blue, 3840 x 2160, one light and one
dark (data/backgrounds; superseding "native 5120 px wide or more"). The
desktop shows its appearance's; the lock and login screens the dark one in
both, since their words are white. The gradient between two tokens (dark:
the chrome to the accent tile; light: the raised to the accent tile) shows
only in the place of a file that is missing or does not load.

Open: dock-on-side details beyond the mirror; the browser draws its own
tab strip under our 34 px bar (keep both for now); cursor size default 24,
now a setting; light glass B; real icon set.

SHARED PANEL AND MENU LOOK (owner, 2026-12-23, from the designs 76, 78, 80 and 81; logical
px at 1x; sash-shell/src/look.rs, sash-theme's `Glass`)

It supersedes the older corners, tints, fills and menu looks of the dock, the launcher,
quick settings, the clock panel and every shell menu where they differ. Pop-up
notifications take the panel's glass and keep their own edge ("CLOCK PANEL AND NOTIFICATIONS
(81)"). The glass windows, the switchers and the indicators keep theirs.

- Corners: the dock and the panels 26 (an icon's 13 and the 13 around it), pop-up
  notifications and the popup of hidden icons 21, menus 13, a menu's rows 8. Padding:
  panels 13, menus 5.
- A menu's row: 34 high, padding 0 10, a glyph of 17, 10, the name 13/500, quiet text or an
  arrow of 13 at the right end. A part's name 25 high, 13/500, quiet. The line between
  parts 1 px, 5 above and below, 8 in from the sides. Widths: a menu 233, a submenu 165,
  the dock's own menu 291, a panel 377.
- Where: 8 from the dock, centred on what was clicked, 13 from the screen's edges.
- Text: DM Sans, as everywhere.
- One at a time: a press on the dock closes the launcher or the panel that is open, and does
  what it does there; what opened a panel only closes it.
- Colours (the tests read these lines; the menus' light lines and quiet text are a
  PROPOSAL: the design draws only the dock and the panels in light):
  - dock dark: tint #15191C at 62%, edge white 8%, highlight white 10%, pointed at white
    8%, chosen white 12%, quiet text white 72%, lines white 20%.
  - dock light: tint #E8ECF1 at 72%, edge white 28%, highlight white 55%, pointed at
    #1B2126 at 8%, chosen #1B2126 at 12%, quiet text #4C555C, lines #1B2126 at 20%.
  - panel dark: tint #15191C at 74%, edge white 8%, highlight white 10%, pointed at white
    8%, chosen white 12%, quiet text white 72%, lines white 12%.
  - panel light: tint #ECF0F4 at 80%, edge white 28%, highlight white 55%, pointed at
    #1B2126 at 8%, chosen #1B2126 at 12%, quiet text #454D54, lines #1B2126 at 12%.
  - menu dark: tint #21262B at 86%, edge white 8%, highlight white 10%, pointed at white
    8%, chosen white 12%, quiet text white 72%, lines white 10%.
  - menu light: tint #F8FAFC at 90%, edge white 28%, highlight white 55%, pointed at
    #1B2126 at 8%, chosen #1B2126 at 12%, quiet text #454D54, lines #1B2126 at 10%.
  - menu over a panel dark: tint #23282D at 98%, edge white 8%, highlight white 10%,
    pointed at white 8%, chosen white 12%, quiet text white 72%, lines white 10%.
  - menu over a panel light: tint #F8FAFC at 98%, edge white 28%, highlight white 55%,
    pointed at #1B2126 at 8%, chosen #1B2126 at 12%, quiet text #454D54, lines #1B2126 at
    10%.
- Transparency (the setting) moves a tint 20 points up or down; a menu is never clearer
  than above (PROPOSAL). With the glass effect off the same tints are solid.
- The edge and the shadows: "THE EDGE OF THE GLASS", below.

WINDOW BAR (owner, 2026-12-25, from the design 89 "One window bar"; logical px at 1x). It
supersedes: the "Windows" lines above and M18b's bar where they differ (the title is the
ordinary bar's only), the reserved third slot (it is minimise), M11b's "no menu, no
double-click action", and the rows apps had under the bar (Calendar first; Files, Text
Editor, Settings, Gallery, Software, System monitor and Calculator as they move).

- The bar: 34 high on every window that is not in a tile or full screen, #15191C in front,
  #1B2024 behind (light #E5E9EC, #EEF1F3). Drawn and handled by sash-wm, so a window whose
  app hangs can still be moved and closed.
- Buttons: close, maximise (restore while maximised), minimise, 34 x 34 from the bar's left
  corner, 102 in all; glyphs 15, a 2 line, white 92% in front and 62% behind (light #1B2126,
  #5A636A). Pointed at: a square 21, radius 5, behind the glyph: close #FF453A, the others
  white 12% (light #1B2126 at 12%), the glyph at full ink. They act when let go over them.
- Any other app: its name centred on the window, 13/500 (13/400 behind), cut with an
  ellipsis, clear of 110 on both sides.
- One of Sash's own apps may fill the rest of the same bar (the file dialog keeps the
  ordinary one: PROPOSAL):
  - Its things are 28 high, 3 from the top, radius 8, 3 apart, the last 5 from the right
    edge. The first starts 113 from the bar's left; where there are no buttons, 5.
  - A glyph button 28 x 28, glyph 17. Words 13/500, padding 0 13. Chosen or pressed: white
    12% with the full ink; not chosen: the secondary token (the design's 72%).
  - The middle is centred on the window: choices side by side, a name (13/500), a search
    field or one button (padding 0 10, the chevron 13, 5 after the words). A search field:
    28 high, radius 8, the small text field's fill; Gallery, Software and System monitor
    420 wide (their own new designs; design 89 drew 233, 255 and 178).
  - The path (design 87): each part padding 0 8, 2 apart, chevrons 13 between, the last one
    600. The room after it, up to the 55 to drag, is a button that makes it a text field (28
    high, radius 8, the small field's fill, no glyph). A search that fills the room has a
    cross at its end: 24 x 24, glyph 15, 5 from the edge.
  - A glyph with words (Calendar's New event): glyph 15, 8 apart, padding 0 16 0 12, 600. The
    one thing to do (Gallery's Save a copy): the accent, its text the text on the accent.
  - Tabs: at most 233 wide,
    padding 0 24, the active one white 12% with its cross (13); at least 89 (PROPOSAL). One
    that is not saved has a dot 7 in its ink at its left end, across from the cross (design
    15 has it in the cross's place; here the cross stays: PROPOSAL).
    End task: #F2879B, 600, padding 0 10.
  - Behind another window all of it goes to the secondary token, together.
  - The keyboard's focus ring is drawn inside a thing: 3 outside does not fit (PROPOSAL).
- At least 55 of the bar is always free, in one piece, to drag the window by. When it gets
  narrow the right's things go into the menu, the first one first; then choices in the
  middle move off the window's middle as little as they need (PROPOSAL; the new Calendar
  design at 720 shows them so); then the middle becomes one button; then a glyph with words
  at the left is the glyph alone (PROPOSAL); then the left's go, the last one first; at last
  the middle is left out (the order of the last two: PROPOSAL). A text field gets narrower
  first, down to 89 (PROPOSAL).
- The free part: drag moves, a double click maximises and restores (400 ms, 5 px:
  PROPOSAL), a right click opens the window menu. A press on a thing is the app's. The
  resize zones stay 8 inside the outline, except over the buttons.
- In a tile: no buttons. The row stays when the app fills it (its things from 5) and there
  is no bar otherwise. While a tile is dragged nothing changes. Full screen: no buttons and
  no bar of sash-wm's; the app's row stays (PROPOSAL).
- Menus under the bar (the app's, behind the three dots; the middle's list): 233 wide,
  padding 5, radius 13, the popover surface (PROPOSAL: the design's is glass; a window's
  own surface has none behind its menus), rows 34, radius 8, padding 0 10, gap 10, glyph 17,
  text 13/500, the keys at the right 13/400, both at the secondary token; a line with 5
  above and below. 4 under the bar; the app's ends at the three dots' right edge, the
  middle's is centred on its button. The button stays pressed while its menu is open.
- The window menu (a right click on any window's bar, or Super+W: PROPOSAL), drawn by the
  shell, the same for every window, at the pointer (by keyboard under the bar's left end):
  Minimise; Maximise or Restore; a line; Keep on top (a tick); Move to workspace (with the
  displays when there are several); a line; Close. The values are the menus' above, on
  glass. A row that can do nothing is disabled.
- Keep on top (PROPOSAL): a floating window stays above the other floating ones, its dialogs
  with it; under a full screen window, the dock and other panels, and the lock screen. For
  the session only. A window that is tiled keeps the choice for when it floats again; the
  row is disabled there and in full screen. It is no window mode.
- Other programs: the portal answers button-layout `close,maximize,minimize:`, and the GTK
  themes draw the same three glyphs.
- Every app alike (PROPOSAL):
  - The sidebar's toggle is the first thing at the left, only while the sidebar is not beside
    the page; "Hide sidebar" (Ctrl+B) is otherwise the menu's last row, after a line. The Text
    Editor's toggle is always in the bar, as design 15 draws it, and so not in its menu;
    Files calls them places, its button is the menu glyph and "Hide places" is in the middle
    of its menu (87 and 88);
    Settings keeps its own in the page (89 draws only the bar). The sidebar over the page
    closed by Escape or a press beside it gives the keyboard to the toggle (the Text Editor:
    to the text).
  - The menu: what did not fit in the bar, a line, what the app does, a line, Hide sidebar.
    Rows have their glyph where the set has one (none for Save).
  - Ctrl+F goes to the search with all of it selected, and closes a sidebar over the page
    (Settings: shows the sidebar its search is in). With no room for the field Search is a
    button, the field has the bar while it is used, and "Close search" (Escape) at the right
    ends it and forgets what was typed.
  - Dialogs darken the window under the bar, not the bar: it can still be moved and closed.
  - The keyboard goes through the bar's things first, then the sidebar, then the page.
- Apps that take their window buttons from the icon theme (libadwaita, Firefox): Sash's icon
  theme (data/icons/Sash) holds only `window-close`, `window-maximize`, `window-restore` and
  `window-minimize` (`-symbolic`): the same 15 px glyphs with their 2 px strokes, in the
  middle of a 16 px icon, painted in the app's own text colour. Every other icon is the
  theme's below it (Adwaita).
- What an app has in its bar is its own design's to say (63, 67, 87, 39, ...); the bar itself is
  as above. What an app can do and its design does not show is behind the three dots.
- Calendar's bar (63 and 67): Show sidebar while it is not beside the page; New event with its
  words; Day, Week, Month, Schedule; the search field (190), and the three dots. Typing shows
  what is found; emptied, it goes back. With no room for the field, Search is in the menu and
  the field takes the views' place while it is used (233, PROPOSAL). Its menu: New event, Add a
  calendar; Your calendars, Sync now; Hide sidebar (PROPOSAL: the designs' Import, Print and
  Calendar settings do not exist in Calendar).

THE EDGE OF THE GLASS (owner, 2026-12-24, from the designs 76 to 81; supersedes every older
line about a glass panel's edge, highlight or shadow; logical px)

- Three lines, each one hairline (1 px times the scale, rounded, at least one device pixel),
  and two shadows (the tests read these lines):
  - glass edge dark: inner edge white 8%, top highlight white 10%, outer edge black 10%,
    contact shadow 0 1 2 black 20%, soft shadow 0 21 55 black 25%.
  - glass edge light: inner edge white 28%, top highlight white 55%, outer edge black 10%,
    contact shadow 0 1 2 black 20%, soft shadow 0 21 55 black 25%.
- Inner edge: a ring just inside the rounded shape, all the way round.
- Top highlight: over the ring, in the same top row of pixels: the shape less the same shape
  one hairline lower. It follows the corners and thins out to nothing on the curve. So the
  top row in dark has 1 - 0.92 x 0.90 = 17.2% white, the sides 8%.
- Outer edge: a ring just outside the shape. It and the shadows are only outside it: the
  glass is never darker for them, and the panel's size, margin and blur do not change.
- Where: the dock, its menus and submenus, the panels, the launcher, the tray popup, the
  volume and brightness indicator, the window and workspace switchers, the emoji picker,
  the windows shown over the dock, Identify, the desktop's menu, the screenshot tool's bar,
  countdown and card, and the toasts. Not the lock screen (its cards keep their own edge),
  windows (their outline) or a toast's More menu (its own line and shadows).
- Who draws what: the panel its two inside lines (`Canvas::glass_edge`); sash-wm what is
  outside, under the panel's surface (sash_blur_v1.set_shadow), because the surfaces end at
  the panel's edge. A toast and the screenshot tool's bar draw all of it themselves: a
  toast's surface has the room, and the tool's shows its own frozen picture under the bar.
  A toast's shadow is left out where the other toasts are, so none lies on their glass.
- The shadow fades with a menu and the launcher as they come and go, and slides out with an
  auto-hiding dock (as strong as the part of the dock still on the screen). The indicator's
  and Identify's goes when they start to fade out.
- With the glass effect off nothing of this is drawn, and the solid look keeps its lines, the
  second one row lower and between the corners only:
  - glass off dark: dock and panel white 8% and white 10%, menu white 8% and white 10%.
  - glass off light: dock and panel white 28% and white 55%, menu black 10% and white 55%.

PANELS (owner, 2026-12-12, from the mockups 08, 09, 11, 12, 13; these
values supersede the lines above where they differ; all logical px at 1x)

Glass (replaces Glass B; Glass A is the chosen look after all): tint
#15191C at 82%, blur 55, saturation 110%; its edge and shadows: "THE EDGE OF
THE GLASS". Used by the dock, the launcher, quick settings, the
calendar, and the Settings window (window glass: radius 13, outline white
14% focused, the focused window shadow). Light glass: not drawn yet (tint
#F3F5F7, same alpha and blur, to verify). Reduce transparency (glass
effect off): the opaque chrome colour.

Glass, changed (owner, 2026-12-15; supersedes the tint and saturation above, the
earlier values kept here to go back to: dark tint #15191C at 82%, light tint
#F3F5F7 at 82%, saturation 110%, and on glass the plain tokens): tint #15191C at 62%
(dark) and #E8ECF1 at 62% (light), saturation 135%. On glass surfaces only (the
dock, the launcher, the popovers, banners, the glass app windows): dark: secondary
text white 72%, tertiary (hints, notification times) white 55%; light: secondary
text #1B2126 at 80%, fills white (pressed and selected 34%, the owner's value; hover
20% and strong 46%, PROPOSAL), lines white 50%. Plain surfaces and window bars keep
their tokens. The opaque page, cards and menus inside a glass window have the glass's
text and the plain fills and lines (Calendar's "Today" on its white page is #1B2126 at
8%, not white 34%).

Glass settings (owner, 2026-12-15: three choices each, not sliders; in Settings >
Appearance, Transparency under Blur strength): Transparency (the closed list's
"transparency", key `transparency`): Low, Medium (default), High, the tint at 82%,
62% (the tint above) and 42%; it changes the tint of every glass surface, the glass
windows' bars and the volume indicator. Blur strength (`glass.blur`): Soft 34,
Medium 55 (default), Strong 89. Low, High, Soft and Strong are a PROPOSAL.

App icons (owner, 2026-12-15, from sash-app-icons.zip; they replace the stand-ins
for Sash's own apps): Files, Software (store), Text Editor and Settings, full colour
with their own rounded background, drawn as given (no plate, no tint) in the dock
and the launcher. The Terminal's is the owner's own terminal.svg
(2026-12-26, in place of the one in its design, 91); the zip's
photos, system monitor, calculator and calendar icons came with Gallery, the System
monitor, the Calculator and Calendar (sash-ui/icons/apps). Software's and Settings' were replaced by the
owner's new store.svg and settings.svg (2026-12-23).

Shared tokens added: tertiary text white 45% (hints, sidebar values and
group headers, Settings notes); faint text white 38% (week numbers);
divider white 12%; text on accent fill #0B1F1E (dark, replaces #14181B)
with its secondary at 72%; accent presets (dark) #5EC4BE (default),
#6EA8FE, #A78BFA, #F2879B, #E8B04B, #7BD389, #F0865C, #C9CFD4 (light
values not drawn yet). Ramp addition: 11 (week numbers only). Chrome glyph
stroke 1.8 at 24 (1.7 since 2026-12-27, "ICONS").

Every text field, focused (PROPOSAL, 2026-12-14): the caret, 2 wide and the middle 40% of
the field's height, in the accent, after the text; in an empty field at the start, over the
placeholder, so a focused field shows before anything is typed.

LAUNCHER (owner, 2026-12-23, design 78 "The app launcher, redesigned"; logical px at 1x; it
replaces every earlier launcher value; sash-shell/src/launcher)

- The panel: 843 wide, radius 26, the panel glass, 8 from the dock and centred on it (dock at
  a side: 8 beside it, centred on the height). As tall as the pinned apps need, up to three
  rows: 672 with three, 549 with two, 426 with one; 147 less with no recent files. The height
  is set when it opens and stays while it is open. Under 900 wide: 5 or 4 apps across, 13 from
  the edges; under 800 high: two rows, then it scrolls (one row where two do not fit,
  PROPOSAL). Lines 1 px, 13 from the sides.
- Search line 68 high, padding 0 17 0 26, gap 13: the glyph 21, the text 21/500, the caret, no
  box and no ring (the caret shows the keyboard). "Pinned" and "All apps" are the
  "SEGMENTED CONTROL" (owner, 2027-01-01; before, two buttons without its box). While
  searching a Clear of 34 x 34, glyph 17, takes their place, and the rest of the best match's
  name follows the caret in quiet text (white 62%).
- Pinned apps: padding 13; cells 136 x 123, radius 13, six across; the icon 72, 13 from the
  top, the name 8 under it, 20 high, 13/500, at most 120 wide. Pointed at: 8%. With the
  keyboard: 8% and a 2 px accent ring inside the cell. A folder: a plate of 72, radius 17, on
  12%, with its first four icons at 24, 6 apart. More than 18: the grid scrolls, the rest
  stays.
- Recent files: a header 34 high, 13/600 quiet; two columns of rows 47 high, radius 13,
  padding 0 13, gap 13: the type's icon 34, the name 13/500 over "Documents, 14:20" (then
  yesterday, the weekday, last week, "12 October") in quiet text; no fill until pointed at. A
  file that nothing opens is quiet and is no control.
- Footer 60 high, padding 0 13: your name 44 high, radius 13, padding 0 13 0 5, gap 10, the
  avatar 34, the name 13/500; power 44 x 44, radius 13, glyph 19. 8% when pointed at, 12%
  while its menu is open.
- All apps: the same cells from A to Z; an app installed less than a day ago first, with
  "New" (11, the accent) under its name. The scroll bar 3 wide, 5 from the right, 13 from
  the top and bottom.
- Results: padding 8 13. The best match 72 high, radius 13, on 12%: the icon 47, the name
  17/500 over what it is, "Enter opens" at the right. Then Apps, Files and Settings, three
  each: headers 34, rows 47.
- A sum: a card 144 high, padding 0 21, radius 13, on 12%: the sum in quiet text, the result
  47/500, "Enter copies it"; under "Also", "Open in Calculator". A currency shows the date of
  its rates.
- Nothing found: 200 high, "Nothing here is called ..." 21/600 and a quiet line, in the
  middle; "Look somewhere else": the app in the store ("Enter shows it", on 12%), "Look in
  every folder", "Search the web". While it is still looking: "Looking in your folders..."
  (PROPOSAL).
- An open folder: the part between the search line and the footer dimmed with #0A0C0E at 45%;
  a card 460 wide, padding 21 26, radius 21, the popover token, a hairline, the shadow 0 13 34
  black 45%; its name 17/600, then rows of three. A click on the name, or F2, changes it.
  "About this app" is the same card with the icon, the name, what the app says about itself,
  where it comes from, and Close (PROPOSAL).
- Rearranging: the held icon follows the pointer, turned 3 degrees, with a shadow; its own
  place is at 28%; the app or folder it would go into has 12%. The others glide (233 ms).
  Within 34 of an icon's middle it makes a folder, elsewhere it moves (PROPOSAL). The held
  icon's shadow is 0 13 13 black 40%.
- Removing an app asks in the footer's place, padding 0 13 0 26, gap 8: "Remove <name>?"
  13/600, "What you made with it stays." in quiet text, Cancel 34 high on 8% and Remove in the
  danger colour on itself at 16% (4.41:1 in dark over a middling wallpaper, under 4.5:1;
  reported). What was done with an Undo stands there too (PROPOSAL). Restart and Shut down
  ask nothing (owner, 2027-01-02): "LEAVING: THE COUNTDOWN".
- Its menus are the menu over a panel: an app's and a file's 233 wide, your name's 233
  (ACCOUNT MENU), power's 165 with Sleep, Restart and Shut down. "Open with" shows the apps
  in the menu's own place, with Back (PROPOSAL).
- Keys: typing always searches; Enter opens the best match; the arrows go through the apps,
  the files and the footer; Tab goes from part to part; Ctrl+1 to 9 opens that pinned app;
  Escape clears the search first, then closes; the Menu key or Shift+F10 opens the menu.
  PROPOSAL: Ctrl and an arrow moves the selected app, Ctrl+Shift+Left or Right puts it in a
  folder with that neighbour, Ctrl+Up takes it out of the open folder, F2 names a folder.
- Dragging an app past the panel's edge, while the desktop shows its items, puts it on the
  desktop: the launcher gets out of the way, the picture is the icon at 55; anywhere else, or
  Escape, makes nothing.
- It opens in 144 ms, fading and rising 13; at once with Animations off.
- "Search the web" opens duckduckgo.com in the default browser (PROPOSAL: the design names
  none).

Dock: see "DOCK" (design 76). Its status button is the one below.
The status button (owner, 2026-12-16, the bottom dock close-up 10): 55 x 55, radius 13,
opens quick settings: no fill at rest, the hover under the pointer, 12% while quick
settings is open. Network
(21 at 5,8) and volume (21 at 29,8) side by side, 3 apart, power (21 x 11 at 17,31)
centred beneath them, 2 lower; the mockup's own glyphs (stroke 1.7 on a 24 grid, the
battery 1.63 on 23 x 12), in the text token at 85%, dim parts at 40%. Network shows
the connection in use: the wired glyph whenever a cable is in, even with Wi-Fi on;
otherwise Wi-Fi, its arcs lit by strength (PROPOSAL: one from any signal, two from
40%, three from 70%; the rest dim); otherwise offline (dim arcs, a slash). Volume
(PROPOSAL): the speaker's two waves lit by the level (none at 0, one to 49%, two from
50%), a cross while muted. Power: the battery filled to its level (the inside 13.6
wide), the danger token under 15%, a bolt while it charges, a plug with no battery.
Read every 5 s (the network every 10 s; PROPOSAL); the volume keys and quick
settings show at once.

Dock popovers: "QUICK SETTINGS (80)" and "CLOCK PANEL AND NOTIFICATIONS (81)" (owner,
2026-12-23); they replaced the quick settings and calendar values that were here.

Settings window: 1220 x 980 (bar 34 + content 946), radius 13, window
glass; the bar is the window glass (no separate bar tone), title 13/500.
- Sidebar 233 wide, padding 13 10 13 13, on the glass. Search 34 high,
  radius 8, fill 8%, padding 0 10, gap 10, 13/400 at 62%, 8 below it the
  account card: radius 13, fill 8%, padding 10, gap 10, avatar 34 (accent
  at 22%; your AccountsService picture when there is one, else your initials),
  your name 13/600, "Your account" 13/400 at 45% (owner, 2026-12-16; the mockups say
  "Account and sync": there is no sync), chevron; opens Users; 8.
- Rows 34 high, radius 8, padding 0 10, gap 10, glyph, label 13/500 at
  62%, trailing value 13/400 muted (white 58%; mockups 40 to 47); selected: fill white 12%, label 92%.
  Group headers padding 16 10 6, 13/600 at 45%. Order (mockups 40 to 47,
  owner 2026-12-16): Network, Bluetooth, Displays, Power, Sound; Personal:
  Appearance, Desktop and dock, Lock screen, Notifications, Apps; System: Users,
  Privacy and security, Keyboard and mouse, Date and time, Storage, Updates, About.
  Power (after Displays, the Power symbol) and Date and time (after Keyboard and
  mouse) are not in the mockups; they keep these places.
- Superseded (owner, 2026-12-26, "ROWS AND SECTIONS"): the
  width (620, but for the Disk Map, 780 for the lock screen's editor) and the section header.
  Page card: margin 8 8 8 0, radius 10, page colour, 1 px hairline, shadow
  0 1 2 black 25%; padding 29 34; content at most 780 wide, centred.
  Title 21/600; description 13/400 at 62%, 2 below. Section header 13/600,
  21 above and 10 below, with an optional note 13/400 at 45%, 8 after it.
- Power page (owner, 2026-12-16), PROPOSAL: the shared section header, rows
  and dropdowns, no new value. Section "When you are away" with the note "Apps playing
  video can keep the screen on"; one group of three picker rows with hairlines between:
  "Turn the screen off after" (1, 2, 5, 10, 15, 30 minutes, Never), "Lock after" (the
  same), "Sleep after" (15 minutes, 30 minutes, 1 hour, 2 hours, Never).
- Date and time page (polkit P2), PROPOSAL: the existing rows and switches;
  the sidebar entry under System after Keyboard and mouse, the Clock symbol; the time
  zone a long dropdown (233, the search box, every zone as "Region / City" so the
  search finds it by either; mockups 40 to 47, 2026-12-16); notes 13/400 secondary 10
  below the card. About's "Computer name"
  card: the name with Rename, or a small field with Save (accent) and Cancel. The
  Network page's password row is followed by a "Save for everyone on this computer"
  switch row (since 2026-12-16 a checkbox in the password dialog).
- System pages (mockups 41 and 42, owner 2026-12-16), PROPOSAL where the mockups
  give no value:
  - Users: your row 34 higher than a row (a card until 2026-12-26), avatar 55 (initials 17/600 on
    the accent at 22%), name 17/600, "Administrator, logged in" secondary, "Change
    picture" a plain button; the full name field 233 wide with Save (accent); other
    people's avatars 29; the add row's glyph on the pressed overlay. "Change picture"
    opens the file dialog (owner, 2027-01-01).
  - Privacy: rows with a 15 glyph before the title (Location, Camera, Microphone,
    Screen) and a trailing count ("1 app", "Off"); read-only rows end in a value 13/400
    secondary, a check glyph in the accent before an "On" value.
  - Storage: at the top (a card with padding 16 until 2026-12-26), gap 13: the used size 34/600,
    "used of … on this computer" and "… free" 13/400 secondary, the bar 13 high,
    radius 6.5, on the pressed overlay, 2 between pieces, each piece radius 6.5. Piece
    colours are the accent presets in the current appearance: Apps teal, Photos and
    video blue, Documents purple, System amber, Other graphite. The key's dots 8. A
    drive's small bar 144 x 5 in the accent.
    While it counts (PROPOSAL): the used and free sizes show at once, "Still counting"
    secondary beside "What is using it", the rows and the bar fill in, and the Trash's size
    stays empty until the end.
  - Updates: the hero a group row 34 higher than a row with a 44 tile (radius 13, the
    accent at 22%, the Updates glyph in the accent), the title 17/600, Check again
    (plain) and Update all (accent); app rows with the app's icon at 29.
    On Arch (PROPOSAL, 2026-12-28, no mockup yet): the same top is about the system, its accent
    button "Update everything", there only while something is waiting; on a page under 480 wide the
    two buttons stand under the words. Under it rows without a heading: how the update goes or
    went, and what is left to do (title, and whole lines under it), and "What pacman says" with
    Show details (the last 13 lines, secondary). Then "The system": Sash with its versions,
    Everything else with Show list, Arch's news with Open; "Every package" while the list shows
    (at most 144 rows, "And N more"); "Apps from Software" with Update all as a plain button.
  - Privacy and security, "Firewall" (PROPOSAL, 2026-12-28, no mockup yet): a row with a title,
    whole lines of 13/400 secondary under it that keep 76 free at the end, and a switch there;
    no switch where it could do nothing. While a press is on its way the switch is disabled. Why a
    press did not work: a note row under it.
  - About: the Sash card a group row 55 higher than a row, padding 0 21, gap 21, the
    word "sash" 34/600, the version 13/500, Copy details a plain button.
  - Keyboard and mouse: step settings (repeat delay, repeat rate, pointer speed) as
    the slider with its value (sash-ui's); a missing device's section header carries
    the note "None connected" and its rows are muted and disabled.
- Authentication prompt (polkit P1), PROPOSAL: a full-screen overlay dimmed with
  black 55% (sash-theme SCRIM, both appearances); a card 377 wide, radius 21,
  padding 21, rows 13 apart, the chrome surface; title 21/600 "Authentication
  required"; the message 13/500 in at most 3 lines; "Asked by", "Whose password" and
  "Password for" 13/400 secondary; whose password as buttons (the chosen one 12%, the accent
  until 2026-12-27; at most 4); the password field with dots; the helper's messages 13/400; Cancel and
  Authenticate (accent) at the end of the last row.
  Too late (2026-12-28), PROPOSAL: under "Asked by" only "The system waits 25 seconds for a password.
  That time has passed, so nothing was changed. Close this and try again." 13/400 and Close (plain).
- Keyring dialog (secret service K1, 2026-12-22), PROPOSAL: the authentication prompt's
  overlay and card (377 wide, padding 21, radius 21, rows 13 apart, the chrome surface).
  The keyring service's title 21/600 in at most 2 lines, its message in the label style
  (3 lines), its explanation small and secondary (5 lines); the password field with dots,
  a second one ("Type it again") for a new password; an extra choice as small words (2
  lines) with a toggle at the end; what went wrong, or "Checking", small and primary (3
  lines); Cancel and the service's own word (accent) at the end, 8 apart.
  For the login keyring (owner, 2026-12-27) the words are Sash's own, PROPOSAL, in the same
  places. None made yet: "Choose a password for your keyring"; "Your keyring keeps the
  passwords your apps save. This password protects them."; "You may be asked for it when you
  log in. Pick one you will remember: without it, what is saved cannot be opened."; two
  fields; Create. One that exists: "Unlock your keyring"; "Type its password, so your apps
  can use the passwords they have saved."; "If you never chose one, try the password you log
  in with."; one field; Unlock.
- Displays (mockup 40, 2026-12-16): the arrangement card 199 high (radius 13, raised,
  hairline), 21 below the description; the display drawn at most 384 x 108 keeping
  its resolution's shape, radius 8, the accent at 14% inside a 2 px accent ring, its
  number 21/600 over "49 inch, main" 13 secondary, 2 apart; the hint 13 muted 16 from
  the left, Identify (a plain button) 13 from the right and 10 from the bottom.
  "Display 1" with the note "49 inch, DisplayPort"; Resolution a long dropdown (233),
  Refresh rate a dropdown (180); Orientation and Variable refresh rate say
  "Not available" (13 muted) at the row's end. PROPOSAL (Scale S3, 2026-12-19): Scale
  ("Size of text and controls") a dropdown (180, like Refresh rate) of 100%, 125%,
  150%, 175% and 200%; a choice goes on the same trial as a mode (the question in the
  arrangement card's place). No new value. PROPOSAL (Orientation, 2026-12-19):
  Orientation a dropdown (180, like Scale) of Landscape, Portrait, Landscape flipped and
  Portrait flipped, in place of "Not available"; a choice goes on the same trial; the
  arrangement drawing keeps the panel's own (landscape) shape whatever the orientation,
  since a wide panel drawn portrait leaves no room for its label. No new value. Night light: the switch row "Warmer
  colours in the evening", Schedule a dropdown (Always on, Manual), Hours a row that
  opens a sub-page (mockup 47) while the schedule is Manual, Warmth a slider 233 wide
  of three stops with the stop's word as the row's detail. PROPOSAL: while a mode is
  on trial its question takes the arrangement card's place (the same card: "Keep these
  display settings?" 21/600, the line 13 secondary, Go back and Keep (accent) 10
  apart, 13 between them); the Hours sub-page "Night light hours" holds From and To,
  each a dropdown 110 wide whose menu is a long list (233, the search box); the hint
  says "Sash drives one display, so there is nothing to drag yet."
- Displays, several (multi-monitor M4.2, 2026-12-20), PROPOSAL: with two or more
  displays the arrangement card (the same 199, radius 13, raised, hairline) draws every
  display at its place and logical size, scaled together to fit the card's width less
  21 each side and 108 high, centred; each display inset 2 on every edge (4 between
  neighbours), radius 8; the selected one as the one display is drawn (the accent at
  14% inside a 2 px accent ring), the others the page surface inside a 1 px ring of the
  tertiary token (owner, 2026-12-20: the pressed overlay and the hairline were barely
  visible in light mode; the ring against the raised card is 5.61:1 light, #5A636A on
  #F3F5F7, and 4.07:1 dark, white 45% over the page = #838688 on #22282C, both over
  the non-text 3:1); its number 21/600, and its "27 inch, main" line 13 secondary 2 below
  only where the drawn display is at least 144 x 60 (the number from 34 high). The
  hint becomes "Drag a display, or select it and use the arrow keys." A drag starts
  after 4 px and snaps flush against a neighbour's side, its edges caught by the
  neighbour's (starts, ends, centres) within 13 px of the drawing; an arrow key moves
  the selected display 34 px of the drawing, then to the nearest flush place that way.
  The section title is the selected display's ("Display 2", the note its inches and
  connector); the group starts with Main display (a dropdown 180 of "Display N"; detail
  "This one: banners, the tray and the desktop's icons show here" or "... show
  there") and gains, after Orientation, Dock position (a dropdown 180 of only the
  sides no other display touches, the detail naming the shared ones, e.g. "Not on the
  right: another display is there") and Default layout (a dropdown 180, Tiled and
  Floating; "How new workspaces on this display start"). No new colour, size or
  radius: every value is one already in this entry or the design's tokens.
- Desktop and dock, Windows (owner, 2026-12-23): after Animations a switch row as the
  others, "Keep the desktop smooth", detail "Keeps memory for Sash; very large apps
  may slow down. Not for Flatpak or services" (shorter since 2026-12-26: rows are 620 wide) (the words PROPOSAL). No new value.
- Displays, brightness (owner, 2026-12-20), PROPOSAL: after Orientation (one display or
  several) a Brightness row: the title and, as its detail, how it works: "Changes the
  display's own brightness" (DDC/CI or a laptop's backlight), "Dims the picture; the
  display's own brightness is not changed" (Sash's colour ramp) or "This display does
  not accept brightness changes" (then "Not available", 13 muted, at the row's end).
  Otherwise the slider with its value ("70%"), as everywhere (until 2026-12-26 the value
  stood before a slider 233 wide), of 21 stops, 5% each, never under 5; while the shell has not read a
  monitor yet "Reading…" (13 secondary) stands in for both. No new colour, size or
  radius.
- Accessibility page, PROPOSAL (2026-12-20, step A2): in the System group after Keyboard
  and mouse, the Tabler "eye" glyph (the set has no accessibility glyph bundled); title
  "Accessibility", description "Help with seeing the screen."; one section "Seeing" with
  one row, the Screen reader switch (detail "Orca reads out what is on the
  screen. Super+Alt+S turns it on or off, also while locked", or, when
  sash-wm says Orca is not installed, "Orca is not installed. Install the orca package,
  then turn this on"; the switch stays). No new colour, size or radius: the shared
  rows' values.
- Identify, PROPOSAL (2026-12-16): the shell shows the display's number for 2 s: a
  card 144 x 144, radius 34, in the volume indicator's glass (opaque chrome with the
  glass off), the number 89/600 centred; centred on the screen on the top layer, no
  keyboard, no input; it fades in 120 ms and out 200 ms as the indicator (at once with
  Animations off).
- Theme cards: three, gap 21; preview 131 high, radius 13, 1 px hairline,
  selected 2 px accent; 10 below it the radio button of "ROWS AND SECTIONS" (until
  2026-12-26: on, the accent with a check; the label 13/500 at 62%, selected 13/600 at
  92%, gap 8).
- Accent swatches: 29 circles, gap 13, padding 4; selected: a 2 px ring of
  the page colour then 2 px of the accent, with a check.
- Superseded (owner, 2026-12-26, "ROWS AND SECTIONS"): the
  card, the padding, the row's height and the slider's knob. Grouped rows: a card of radius 13, raised colour, 1 px hairline; rows 55,
  padding 0 16, gap 13, hairline between rows; label 13/500, detail
  13/400 at 62%. Toggle 44 x 25 radius 13 (on: accent; off: white 12%),
  knob 21 white, inset 2, shadow 0 1 2 black 35%. Slider 233 wide: track 5
  radius 3 white 12%, accent fill, knob 17 white shadow 0 1 3 black 40%,
  value 42 wide right aligned 13 at 62%. Picker in place (lists a page pages
  through itself: time zones, resolutions, the night light times): the value 13 at
  62% and a chevron, gap 8; other choices are dropdowns or segmented controls
  ("SETTINGS, mockups 40 to 47").
- PROPOSALS, not in the mockup (for the owner): the blur slider has five
  stops, 13, 21, 34, 55 and 89 px (the mockup shows only "55 px" with the
  knob at 55% of the track, which suggests 0 to 100); the interface font
  offers DM Sans at 13, 14 and 15 px. A picker in place opens its choices
  below its row (superseded for every other choice by the dropdown and its menu,
  mockups 40 to 47). The theme cards
  draw a small window in each appearance's tokens over the stand-in
  wallpaper (the mockup's preview gradients are not in this spec).
ROWS AND SECTIONS (boards 70, 71 and 73 in docs/components; owner, 2026-12-26: "just do
what it says in the components"): every app uses sash-ui's (`rows`, `controls::add_radio`);
none has its own. It supersedes the grouped rows, the section titles and the radio buttons
above and in the apps' own parts wherever they differ.
- A page is at most 620 wide (`rows::PAGE`), centred in its window (the boards do not say; it
  was so). Wider: the Disk Map (its own) and the lock screen's widget editor (780).
- Section heading: 34 high, 21 above it, 13/600; an optional note 8 beside it, 13/400 muted;
  one quiet button at the end at most. A page that begins with rows and no heading has 21
  above them.
- Rows stand on the page with a hairline between them, no box and no line above the first or
  below the last. 47 high, 55 with a second line, higher when that line wraps; gap 13; the
  title 13/500, the second line 13/400 secondary. A glyph at the start 17 secondary; an app's
  picture 28. At the end: a value 13 muted; a way in is the value and a chevron right 13
  muted; a dropdown there has no fill until it is pointed at.
- Pointed at: the overlay at 5% over the row, radius 8, reaching 8 past the words on both
  sides; pressed 8%. The boards do not show this. Only a row that does something shows it.
- A click anywhere on a row works its control when that is one clear thing: a switch, a
  checkbox, a radio button, a dropdown or the way to another page. On a row with a slider,
  several choices side by side, several controls or a red button, only the control works. The
  keyboard stops at the control, once a row.
- Radio button: 17 round; chosen, a ring of the accent 5 wide around the text-on-accent
  colour; not chosen, a ring of 1.5 muted; pointed at and pressed, the overlay inside it. The
  label 13/500, 10 beside it; a second line 13/400 secondary. Disabled: the ring is the overlay
  at 12% and the label secondary. The keyboard's ring goes round the circle only; one tab stop
  for the group, the arrows move, Space chooses. The cards for the theme and for the dock's
  side have it under their picture and are pressed as a whole.
- A slider's knob is white with a line of black 12% (1 wide, outside it) and a shadow 0 1 3
  black 35%, so that it shows on a white page. On glass, and over a video, it keeps its own.
- The frame of a page (round only at the top left, against the bar and the window's edge) is
  the boards' too and comes with the sidebars, in a later step for every app at once.

GROUP HEADING (board 94 in docs/components; owner, 2026-12-27): sash-ui's
(`group_heading`), over a part of a long list or of icons. Files has it.
- 34 high, 13 above every one but the first; no line, no box. The name 13/600, 13 in (in
  icons 26, over the first cell's picture); the count 13/400 at 72%, 8 after it; the arrow
  13, 8 after that: down, or right while the group is folded.
- "Select all" at the right, 13 from the edge: 28 high, 13/500, radius 8, padding 0 8, the
  quiet button of "BUTTONS AND CHOICES".
- The arrow and "Select all" show while the heading is pointed at anywhere, and while the
  keyboard is on either (PROPOSAL: no hidden controls); the arrow always while the group is
  folded. They come and go in 144 ms; their room is always there, so nothing moves.
- A click on the heading folds the group or opens it, at once (PROPOSAL: not animated).
- While its group is scrolled past, the heading stays at the top of the list on the page's
  own colour with a 1 px hairline under it; the group's end pushes it out, and the next one
  follows 13 below. It moves by whole physical pixels with the list, also in a glide. What is
  under it cannot be pressed through it.
- Keyboard: Tab stops at the heading and at "Select all"; Enter and Space work them; the
  arrows stay among the files. The ring goes round the words. Pressed: the overlay at 8%.
  Disabled (nothing in Files is): the words at 62%, no arrow, no "Select all".
- For a screen reader: a heading of level 2, "Today, 2 items", open or folded; the button is
  "Select all of Today".

BUTTONS AND CHOICES (boards 70 and 71 in docs/components; owner, 2026-12-26, built
2026-12-27): every app and the shell's windows use sash-ui's (`controls`); none has its own but
those listed at the end. It supersedes the buttons, switches, checkboxes, segmented controls,
sliders and level bars above and below wherever they differ. What a board does not show is
marked PROPOSAL.

STATES (board 70):
- Pointed at: the overlay at 5% over what is there; pressed: 8%. Nothing grows, shrinks or gets
  a line. The two fade in 144 ms (at once with Animations off). The keyboard: the focus ring, 2
  wide, 3 outside.
- Disabled: no fill, a 1 px hairline, the words and glyph in the secondary token. What is ticked,
  chosen or on stays filled, in grey, so it still says what it is.

BUTTONS:
- 34 high, radius 8, padding 0 16; with a glyph (17, 8 before the words) 13 at that side. 13/500;
  the accent and the danger button 13/600. As wide as its words; in a width of its own the
  words are in the middle.
- Plain: the overlay at 8%. On a shell panel its glass keeps the weaker step it had. Accent: the
  accent fill, no line. Danger: the danger at 16%, words in the danger colour, no line; also for
  Force quit (until 2026-12-27 it was filled). Quiet: no fill until pointed at.
- Icon button: 34 square, radius 8, glyph 17, no fill; chosen 12%; 3 apart. In a bar's search or
  find box 28 (PROPOSAL).
- With a menu: padding 0 13, the arrow 15, 8 after the words. Split: the button and a half of 34
  with the arrow, between them a line 1 wide, 8 from the top and the bottom, the words' ink at
  35%; each half shows its own state (PROPOSAL).
- Working: a ring of 17 in the glyph's place in the accent; it stands still (the boards do not
  say whether or how fast it turns).
- One of several, as words side by side (PROPOSAL; whose password, what to share, a region, a
  weekday): quiet buttons, the chosen one 12%.

SWITCH: 44 x 25, on the accent, off 12%; the knob 21, white, 2 in, with a small shadow. The knob
glides to its side in 144 ms, from where it is drawn when it is turned back on the way, and the
track's colour goes with it; at once with Animations off. It glides for every change seen: a
press, the system's answer to it, or a change made elsewhere. A page just opened shows it at rest.

CHECKBOX: 17, radius 5. On: the accent, a tick 12 with a line of 3 (at 24) in the text on the
accent. Some of several things: a line instead of the tick. Off: a ring of 1.5 muted. The label
13/500, 10 beside it. In Calendar the box has the calendar's colour (PROPOSAL).

SEGMENTED CONTROL: 34 high, radius 8, 8%, 3 in; segments 28 high, radius 6, padding 0 12, 2
apart, 13/500, the chosen one 12% and primary, the others secondary. Up to three choices; more is
a dropdown, but for Calendar's four views in its bar and the dock's workspaces.
The fill slides from the old choice to the new one, in place and in width, in 144 ms, as a
switch's knob does (owner, 2027-01-01): from where it is drawn when another is chosen on the way,
for every change seen, at once with Animations off, and at rest on a page just opened. The names
fade between the two colours with it; one passed over stays secondary. In the window bar the same,
28 high and without the box. Numbers (the dock's workspaces, PROPOSAL): each segment 28 x 28, in a
row, or in a column on a side dock.

SLIDER: the track 5 high over the whole width, 12%, the accent to the value; the knob 17, white, a
line of black 12% just outside it and a shadow 0 1 3 black 35%. With a middle: the accent goes
from the middle, marked by 1 x 9 muted. The keyboard's ring goes round the knob. Disabled: the
level and the knob in grey. A video's seek bar keeps a knob of 13 and its own track.

LEVEL BAR: 34 high, radius 13; 12%, the accent to the level, cut straight; the glyph 20, 10 from
the left, in the text on the accent where the level covers it. Compact: 21 high, radius 8.

ICONS: the glyphs' line is 1.7 at 24 everywhere (until 2026-12-27 1.8 or 2), the checkbox's tick 3,
the arrow of a menu button 1.9. The three window buttons keep 2. The lock and the login screen keep
2 and their own buttons.

Kept with their own look, for the boards say nothing about them: buttons over a picture or a
video, the screenshot tool and its card, toasts, close buttons of 21, the launcher's account,
power and page buttons, the Calculator's keys and its angle chip, the Terminal's pill, the
Undo pill in Files, the copy button in Properties.

SETTINGS, mockups 40 to 47 (owner, 2026-12-16): the shared values of the redesign.
Every page uses them; the mockups' sample text (names, networks, fonts, counts) is
sample data. Text is DM Sans (owner, 2026-12-26; until then Settings kept Manrope).
- Tokens added (sash-theme): popover #262C31 (light #FFFFFF, PROPOSAL), the menus'
  and dialogs' surface; danger #F2879B (light #B4233F, PROPOSAL), its fill the danger
  at 16%, for actions that cannot be undone; muted text white 58% (light the
  secondary), for sidebar values, search counts and pages, hints; dialog scrim
  #080A0C at 50%, over the window while a dialog shows. Ramp addition: 26/500 (a code
  to compare, tabular).
- Sidebar: rows as above; the value at the right is the page's state at a glance
  (Network: the network in use, "Wired" or "Off"; Bluetooth: On or Off; Storage: "62%
  used"), 13/400 muted; a page with nothing to say shows none.
- Search (mockup 46): while the field holds text the results replace the account
  card and the pages: the count ("3 results", "No settings match") padding 8 10 6,
  13/600 muted; results 48 high, radius 8, padding 0 10, gap 10, the page's glyph 17
  at 62%, the setting 13/500 over its page 13/400 muted (a page found by its name
  says "Page"). Every word typed must match a row's title or its other words. A
  result opens its page with the row (or section title) outlined: the accent at 14%
  inside a 2 px accent ring, radius 8 (the mockup's square ring would cross the
  card's rounded corners), until another page opens. Escape ends the search.
- Section titles and rows: "ROWS AND SECTIONS" (until 2026-12-26 13/600, 21 above, 10
  below; rows 55 in a card).
- Dropdown (mockups 40, 41): 34 high, radius 8, white 8%, padding 0 8 0 13, gap 8;
  the value 13/500, a chevron down 15 at 62%; 180 wide (a long list 233); open: white
  12% with a hairline. An app's icon 21 before the value where the choices are apps.
- Menu: under its dropdown, 5 below (above it when it does not fit), its right edge
  on the dropdown's, at least as wide; padding 5, radius 13, the popover colour, a
  hairline ring. Rows 34 high (48 with a second line, 13/400 at 62%), radius 8,
  padding 0 10 0 8, gap 8: a tick column 15 (the chosen row's check, primary), an
  icon 21 where there are icons, the label 13/500; hover white 8%. A row that leaves
  the list ("Choose another app") comes last after a divider (a hairline, margins 5
  8) and is never filtered. Up to 8 choices show at once; a long list (9 or more) has
  a search box on top (34 high, 5 above the rows) and shows 6 rows that scroll (the
  arrows at the edge, the wheel) with a bar 3 wide, faint, 5 right of the rows, as
  long as the part shown.
  One tab stop: the arrows move, Enter chooses (the keyboard goes back to the
  dropdown), Escape or a press outside closes it.
- Segmented control (mockup 41; now "SEGMENTED CONTROL"): 34 high, white 8%, radius 8, padding 0 3, gap 2;
  segments 28 high, radius 6, padding 0 12, 13/500; the chosen one white 12% with
  the primary text, the others 62%. One tab stop, the arrows move. A setting of up to
  three values is segmented (Dock position, New windows, Blur strength, Transparency,
  Night light, Warmth, Cursor size), more a dropdown.
- Slider with its value: 291 wide, the slider then the value 48 wide, 10 apart,
  right aligned, 13 at 62%.
- Buttons (superseded 2026-12-27, "BUTTONS AND CHOICES"): 34 high, radius 8, padding 0 16. Plain: white 8%, 13/500. Accent: the
  accent with a 1 px accent ring, text on the accent fill 13/600. Danger: the danger
  at 16% with its ring, danger text 13/600.
- Dialog (mockups 43, 44): the window dimmed by the dialog scrim; a card 440 wide,
  padding 26, radius 21, the popover colour, a hairline ring, centred; title 21/600;
  message 13 at 62%, at most 3 lines (line height 1.5: 3 between lines), 8 below the title and 21 above the content;
  content 13 apart; buttons 96 wide, 10 apart, at the end of the last row, 26 below
  the content: Cancel (plain) and one action (accent, or danger for one that cannot
  be undone). The window under it takes no input; Escape is Cancel.
- Checkbox (superseded 2026-12-27, "BUTTONS AND CHOICES"): 17, radius 5; on: the accent with a check 12 in text on the accent fill;
  off: a 1.5 px ring of the muted text; the label 13, 10 after it; the focus ring
  goes round both, radius 5.
- Password field: the field 34 with an eye 15 at its right end ("Show password",
  "Hide password").
- A code to compare (mockup 44): one cell per character, 44 x 55, radius 10, white
  8%, 26/500, 8 apart, centred.
- Press keys (mockup 45): a box 34 high, radius 8, the accent at 12% inside a 2 px
  accent ring, padding 0 10, gap 5: the keys held as caps (25 high, radius 6,
  padding 0 8, white 8% with a white 8% ring, 13/500) and the hint 13 at 62%; then
  "Esc to cancel" muted, 10 after it. Escape backs out.
- The window's bar (design 89, owner, 2026-12-25): in the middle the name of the page, or of
  the sub-page; at the left, on a sub-page, the way back (a chevron left, "Back to <page>",
  Escape). Nothing at the right. The page keeps its own heading, and the sidebar's toggle and
  the search stay where they were (PROPOSAL: the design draws only the bar). The window is
  1220 x 1014 with its bar.
- Sub-page header (mockup 47), its back button now in the window's bar: the page's name 13 at 62% over the
  sub-page's title 21/600; the content 21 below. A row that opens a sub-page ends in
  its value (muted) and a chevron right 15 at 62%.
- Wallpaper thumbnails: 89 high, radius 13, gap 13, padding 4; selected:
  2 px page ring then 2 px accent; others 1 px hairline.
- Lock screen page (owner's mockup 46, 2026-12-16): the title's line "What you see
  before you unlock. The login screen follows it."; 21 below it a live preview, the
  content's width and a 5120 x 1440 screen's shape (620 x 174; 780 x 219 in the widget
  editor), radius 13, a hairline,
  the lock screen drawn by its own code (every change shows at once). PROPOSAL: under it
  (13) one row for the presets: "Preset N of M" over "The lock screen shows this one"
  (else "Not in use: Use shows it when locked"), Use, Delete ("Preset N deleted" and
  Undo after it) and a dropdown of the presets ending in "New preset" (at most 8).
  "Picture": Use, a dropdown ("Same as wallpaper" / "Changes when the desktop does", "A
  plain colour" / "Dark, or any colour you pick", "Pictures from a folder" / "A new one
  each time it locks", the last picture of its own, "Choose a picture" opening the
  gallery); then by the choice a row of the six lock colours (the accent swatches'
  style), "Folder" (a dropdown of the folders the gallery found pictures in; PROPOSAL),
  or "Also the desktop wallpaper" with its switch; "Blur the picture" / "Keeps the
  clock easy to read on a busy picture", a slider over BLUR_STOPS with its value ("Off",
  "34 px"). "Clock": Position (Top, Middle, Bottom left, segmented), Show the date.
  "Shown when locked": Notifications (Count only, Hide), Widgets (a sub-page row, its
  value the one widget's name, "N placed" or "None").
- Widget editor (owner's mockup 47): the sub-page header ("Widgets"), 21, the screen
  preview, 21, the band of the places zoomed (the content's width x 250: the screen's
  1751 x 561 px from 60 left of the band and 34 above it; PROPOSAL), radius 13, a
  hairline, drawn with the free cells' plates; on each free spot (the centre as one 2 x 1
  spot) a plus 21 in white 96%. The places' names under it, 8 below, 13 muted, centred
  on each place ("Left, 6 spots", "Centre, one wide widget", "Right, 6 spots"); 13 below
  the help (13 secondary) and a line on the keys (PROPOSAL); 21 below a group with
  "Start over" / "Back to Music only" and Reset (and "World clock cities" while a world
  clock is placed). A plus opens a menu 291 wide (PROPOSAL) under it: "Add a widget",
  each kind that fits there (its glyph 15, its name, a line on it), then "Pick a size"
  with the sizes that fit ("1x2" over "1 row, 2 cells wide") and "Back to the widgets".
  The selected widget: a 2 px accent ring of radius 11; handles white with a 1.5 px
  accent ring, 10 round on the corners, 6 x 20 on the sides, 20 x 6 on the top; above it
  (6 off, under it when there is no room) a label 30 high, radius 9, the popover colour
  with a hairline: its size 13/600, a divider 1 x 15, a bin 24, radius 6, the danger at
  20% with the trash glyph 15; while resizing the label shows only the size on the
  accent. A handle within 13 px takes the press; a press moves past 4 px before it drags
  (PROPOSALS).
- World clock cities (K2, PROPOSAL; from the widget editor): a row per city (its name
  15/500, its zone secondary; Change and Remove, Remove off for the last) and "Add a
  city" while under 3. Change and Add open "Choose a city": Back; "Region" with a chip
  per region (since 2026-12-27 a quiet button, the chosen one 12% with a check; "Other"
  for UTC; three a line and two cities a line when the page is under 560, PROPOSAL); "City" with the region, its cities as chips 4 a line, 6 lines a page
  (Previous, More, "Page N of M"), the city being changed chosen, the clock's other
  cities off.
- Appearance (mockup 41, 2026-12-16): the wallpaper's section title has the chosen
  picture's name (13 tertiary) and a plain button at its right end, "Add pictures"
  since 2026-12-18 (it opens the file dialog; see "Wallpapers you pick" below). "Interface font" shows the bundled font's name (13 at 62%) before the
  size dropdown (the font itself is fixed). Icons on the desktop moved to Desktop and
  dock.
- Desktop and dock (mockup 41, 2026-12-16): the dock position is three cards like the
  theme cards (radio and name under each), each the stand-in wallpaper 89 high, radius
  13, with the dock drawn on its edge: PROPOSAL, a bar 99 x 8 at the bottom (8 x 34 on
  a side), 10 in from that edge, radius 4, the text token at 75%. Then a group: Icon
  size (a slider with its value, five stops), the hide and tray switches. Workspaces
  says how to reach them ("Super+1 to 9, Super+Tab", 13 at 62%) under the line "One
  empty workspace is always at the end". No gap sliders and no
  window-button side (owner, 2026-12-16).
- Notifications (mockup 41, 2026-12-16): Do not disturb and "On the lock screen" (a
  plain row saying what the lock screen shows: it has no setting, so not the mockup's
  sub-page row) in one group 21 below the description; Toasts as two read-only rows
  (Top right, 5 seconds: fixed, so no dropdown); Apps: a row per installed app (those
  with a rule first, then those that say they notify, then the rest) with its icon 21
  (ITEM_ICON), its name 13/500 and a dropdown (Toasts, Panel only, Off), six a page
  with Previous and Next. Not drawn
  (nothing behind them yet): "Turn it on by itself", "Play a sound" and the "and
  sound" choices.
- Apps (mockup 41, 2026-12-16): "Opens by default" dropdowns with the app's icon 21
  before the name and in each menu row; "Installed" with its count (13 tertiary) and
  "See all" (plain button) when more than four; rows: icon 21, name 13/500, size
  13 muted, then PROPOSAL a plain "Uninstall" button (the mockup's chevron to a
  detail page is not built; Uninstall asks first, danger action). "When you log in":
  one sub-page row, "Apps that start by themselves", its value "N on".
- Lock screen page (owner, 2026-12-15; PROPOSAL, from the parts above): "Presets" with
  "N of 8"; the presets as previews in the wallpaper thumbnails' style (89 high, 4 a
  line, gap 13), each the lock screen drawn small as a screen 720 high (the picture's
  shape decides its width), a stand-in music card where the music widget is; the
  picked one has the accent ring; under each "Preset N" (", in use") 12/400 secondary;
  a New tile like the Add tile. Under them Use, Customize and Delete (with Undo after
  it: "Preset N deleted" and Undo). The editor replaces the page (Back, "Customize
  preset N"): the preview 233 high with the grid of 6 cells; "Wallpaper" with "The
  desktop's", the found pictures and Add (the same gallery); a row "Also the desktop
  wallpaper" with its switch (off while the picture is the desktop's); "Widgets" ("N of
  6 cells used"), a row per widget (its name, its cells; size chips 1 x 1, 2 x 1, 3 x 1
  34 high, radius 8, the chosen with a 2 px accent ring and a check; move left and
  right; Remove); with a world clock, "World clock cities" ("N x 1 shows the first N")
  with a row per city (its name 15/500, its zone secondary; Change and Remove, Remove
  off for the last) and "Add a city" while under 3; "Add a widget", a row per kind with
  Add. Change and Add open "Choose a city" in place of the editor (K2, PROPOSAL): Back;
  "Region" with a chip per region (the chips above; "Other" for UTC); "City" with the
  region, its cities as chips 4 a line, 6 lines a page (Previous, More, "Page N of M"),
  the city being changed chosen, the clock's other cities off.
- Network and Bluetooth pages (mockups 40, 41, 44 and 45, 2026-12-16; supersede the
  Settings parts of B2 and B3 below; the quick settings tiles are unchanged). From the
  mockups: rows 55; a row's glyph 17 (secondary), the lock 15 (tertiary); the network in
  use with its glyph in the accent, "Connected, <speed> Mb/s", the lock, "Details" and a
  chevron; sections "Other networks", "Wired and VPN", "Sharing" (Network) and "My
  devices", "Nearby" (with "Looking for devices" while searching), "Files" (Bluetooth); a
  device's tile 28 x 28, radius 8, white 8% (the pressed overlay) with its glyph 17; the
  battery an outline 19 x 11 (radius 3, 1.4 wide, secondary) around a fill 7 high
  (radius 1.5, primary) as wide as the charge, 6 to its percentage; Connect and Pair as
  plain filled buttons; the password dialog (title "Password for <name>", the message,
  the password field with its eye, "Join automatically from now on", Cancel and an
  accent Connect); the pairing dialog ("Pair with <name>?", the message, the code in
  the large cells, Cancel and an accent Pair); Forget asks in the red dialog. PROPOSALS
  (not in the mockups): the signal as a word (Strong, Good, Weak) at the right of each
  network; a More button (the dots glyph, 15) with a menu (Forget; Disconnect and Forget
  for a device) in place of inline Forget buttons; "Save for everyone on this computer"
  as a second checkbox in the password dialog; the hidden-network dialog (a "Network
  name" field over the password rows); the network's Details sub-page (Signal,
  Security, Speed, IP address, Router; Disconnect and a red Forget); "Add a VPN" as a
  sub-page listing the .conf files in Downloads and the home folder (newest first,
  at most 50), a dialog "Add <file>?" saying where it connects, whether all traffic
  goes through it and that PreUp and PostUp are never run, then Cancel and an accent
  Add; a VPN's row glyph the shield (Privacy), a hotspot's the Wi-Fi glyph and a
  device's the nearest of the set (Volume for audio, Keyboard for keyboards and mice,
  Desktop for computers and displays, Bluetooth otherwise: Tabler's headphones, mouse,
  phone and broadcast glyphs are not in Sash's set); while the hotspot runs its row
  says "Join <name> with the password <dots>" with Show or Hide; Proxy and "Receive files"
  say why they are not available, with their controls disabled; a "Search for devices"
  row with Search or Stop under Nearby; at most 12 rows a page (Settings does not
  scroll): the weakest networks or the last paired devices are cut with a line saying
  how many; the hotspot's network name "Sash hotspot" and a 12-letter password without
  look-alike letters.
- PROPOSALS (B3, 2026-12-12; the mockups show only the connected device): the
  quick settings Bluetooth tile's second line is the connected device's name,
  "2 devices", "On" or "Off", and a press switches Bluetooth. Superseded for Settings
  (2026-12-16, "Network and Bluetooth pages" above): the Settings
  Bluetooth page uses the Network page's parts: a "Bluetooth" group (title,
  status, the switch), a "Paired devices" group (the name at 13/500, "Connected"
  or "Not connected" and the kind as a word at 13/400 secondary, a plain Connect
  or Disconnect button), and a secondary line saying pairing is not built.
- PROPOSALS (B2, 2026-12-12; the mockups show only the network in use): the
  quick settings Wi-Fi tile's second line is the network's name, "Connecting…",
  "Not connected" or "Off", and a press switches Wi-Fi. Superseded for Settings
  (2026-12-16, "Network and Bluetooth pages" above): the Settings Network
  page uses the existing page parts only: a "Wi-Fi" group (title, status, the
  switch), a "Networks" group of grouped rows (the name at 13/500; "Connected",
  "Saved", "Password", "Open" or "Not supported (enterprise or WEP)" and the
  signal as strong (67% and up), good (34% to 66%) or weak at 13/400 in the
  secondary token; a plain Connect or Disconnect button), at most 6 networks
  with a line counting the rest; while the page shows, rows keep their places
  and new networks come last; a password row under the chosen network (the compact text field drawn
  as dots, an accent Join button, a plain Cancel); the last join's outcome as a
  secondary line under the list.
- PROPOSALS (B1, 2026-12-12): the volume bar, the brightness bar and the
  Sound page's sliders move in 5% steps (21 stops); brightness never goes
  below 5%. The keyboard's volume and brightness keys move by the same 5% (volume
  up unmutes; volume stops at 100%, brightness at 5%; owner asked for the keys,
  2026-12-15; the step PROPOSAL); no on-screen indicator yet. The level bar's glyph
  is drawn in the on-accent text colour
  once the level covers it. A muted output shows the muted glyph.
- PROPOSAL (night light, 2026-12-14; its Settings rows superseded by mockup 40,
  "Displays" above): the warmth stops Mild 4500 K, Medium
  4000 K (default), Strong 3400 K; each channel of the gamma ramp scaled by
  the black-body colour relative to 6500 K (red 1.00; green 0.86, 0.81,
  0.75; blue 0.75, 0.66, 0.54). No fade: the change is at once. Settings'
  Displays page: a "Night light" group with one row (the title and its
  line, what is chosen in the secondary token, e.g. "20:00 to 07:00,
  medium", and a Change button) that opens a view in place of the page,
  as the shortcut list does (Back and the title, a secondary line, then one
  group: Night light (Off, Always on, Scheduled), From, To and Warmth, each
  a picker row). The times are half hours written as the clock setting
  says, in pages of two lines of 84 px slots with Earlier, Later and
  "Page n of m" (as the resolution picker), opening on the page with the
  chosen time. When the display cannot be warmed, the view's secondary
  line says so. The Displays page's "Not available yet" group became the
  Display heading's note (tertiary), so the page fits its least size with a
  mode on trial.
- Sound (mockup 40, 2026-12-16): Output: "Play sound through" a dropdown, Volume (the
  slider with its value, "Muted" while muted), Mute (a switch; the mockup's Balance is
  not built); Input: "Record with", "Input volume", Mute (the mockup's level meter is
  not built); Apps with the note "The same list the volume arrow opens in quick
  settings": each row the app's icon 21 (a press mutes or unmutes it, as in quick
  settings), the name 13/500 (secondary while muted), the slider with its value
  ("Muted" while muted). The mockup's Alerts section is not built (no alert sounds,
  no volume over 100%).
- PROPOSAL (per-app volume, 2026-12-14; its row superseded by "Sound" above): the
  Sound page ends in an "Apps" section, a group with one row per app playing sound (wpctl's stream
  name, client text, in the label style): the name, the same slider and
  value as the device rows (5% steps), and a mute switch; hairlines
  between rows; with none, "No app is playing sound." (secondary). The list
  is read every 2 s while the page shows; at most 16 apps.
- Wallpapers you pick (owner, 2026-12-18; replaces the Appearance gallery of
  2026-12-12, which the Lock screen page's "Choose a picture" still uses: Back and
  the title, a secondary line, thumbnails in 5 columns and 4 rows with the name under
  each, small, secondary, rows 13 apart, Previous, Next and "Page n of m" 21 below).
  The Appearance wallpaper pictures are a grid of 5 columns, rows 13 apart, tiles 5
  apart (the thumbnails as above): the default, the wallpaper in use when it is none
  of the others, the pictures you picked (newest first) and at most 10 of the
  system's (PROPOSAL). Under each tile, 4 below it, a line 21 high (PROPOSAL): the
  name (small, secondary, 4 in from the left); a picked picture's line ends in a
  Remove button 21 x 21 (PROPOSAL) with the close glyph 15. A note (13 secondary,
  10 above the grid) says why Add showed no dialog, what was left out, or that the
  row is full. After a removal a group row "Picture removed from the row" with Undo
  sits 13 above the grid.
- PROPOSALS (B4, notifications, 2026-12-12; the mockups draw none; the owner
  accepted docs/notifications-investigation.md): a banner is a glass card 377
  wide (the popover's glass, radius 21, padding 13), one top-layer surface per
  banner, 13 from the top and right of the usable area, banners 8 apart,
  newest at the top, at most 3 shown. Inside: a header row 21 high (the app's
  icon 21, the app name and the time at 13/400 secondary, 8 apart; a close
  button 21 x 21 on the right with the 15 px close glyph, radius 5, the hover
  overlay), 8 below it the summary at 13/600, then the body at 13/400 in at
  most two lines, the last cut with an ellipsis; actions 8 below as plain
  buttons 34 high, 8 apart, at most 3 (an app's default action is the first,
  "Open"). Lines are 21 apart. A picture an app sends (image-data) is kept at
  most 89 x 89. A banner stays 5 s
  (an app's own time if it gives one; never for critical or 0); the pointer
  over it stops its time, and leaving gives it the full time again. It
  appears and goes at once (sash-wm animates no layer surface; the Motion
  values would apply if it did). Do not disturb shows critical banners
  only. The Settings Notifications page: a "Notifications" group saying who
  shows notifications (Sash, another program, or none: no session bus) and
  where Do not disturb is (quick settings).
- PROPOSALS (B4b, the list, 2026-12-13; the mockups draw none): in the
  calendar popover, in the agenda card's place while no calendar source
  exists (the agenda returns with one): the same card (radius 13, fill 8%,
  padding 8 13). A header row 34 high: "Notifications" at 13/600 and a "Clear
  all" button (the footer's text button: 34 high, radius 8, fill 8%, padding
  0 13). Rows 55 high (the agenda's row), 13 apart inside: the app's icon 21
  (the bell glyph when it sent none), the summary at 13/600 over one line of
  the body at 13/400 secondary (the app's name when there is no body), the
  time at 13/400 secondary, a close button 21 x 21 with the 15 px close glyph,
  radius 5. Newest first, 3 to a page; past one page a row 34 high with "Page
  n of m" at 13/400 secondary and the month's 34 x 34 arrows. Empty: "No
  notifications" at 13/400 secondary. The card is one keyboard group (Tab
  reaches it, the arrow keys move inside it).

FILES (owner, 2026-12-25, from the designs 87 (the window), 88 (menus and Properties) and
93 (tabs); logical px at 1x; sash-files/src/app.rs, sash-theme's `Glass::App` and `files`)

It replaces the window of mockup 15 (2026-12-13): the 47 px tab row, the 55 px toolbar with
its grey boxes and the grey path field, the headers "Favourites" and "Devices", the usage
bars, the headings "Folders" and "Files" with their counts, the sizes under names, the 44 px
list header, the details pane's grey preview box and its Open button, and the status bar.
Text: DM Sans, 13/500 where nothing else is said. The design draws dark and, for the window,
light; light values of the menus' own, the pill's shadow and Properties are a PROPOSAL.

- Colours (the tests read these lines):
  - app window dark: tint #15191C at 74%, page #1D2226, pointed at white 8%, chosen white
    12%, quiet text white 72%, lines white 8%.
  - app window light: tint #E8ECF1 at 82%, page #F7F9FB, pointed at #1B2126 at 8%, chosen
    #1B2126 at 12%, quiet text #454D54, lines #1B2126 at 10%.
  - files dark: pill #2B3137 at 94%, pill line white 12%, pill shadow black 30%, held tab
    #3C4248 at 98%, held shadow black 45%, picture shadow black 35%, dialog dim black 45%,
    dialog shadow black 50%.
  - files light: pill white 96%, pill line #1B2126 at 12%, pill shadow black 30%, held tab
    white 98%, held shadow black 45%, picture shadow black 35%, dialog dim black 45%,
    dialog shadow black 50%.
  - Blur 55, saturation 135% in the design; Sash's glass keeps its own saturation (110%).
- The window: 1500 x 947 with its bar, at least 506 x 340.
- The bar: Files' things in Sash's own window bar ("WINDOW BAR"; without it the same row
  under the ordinary one). They start over the files, 241 in: Back and Forward (with nowhere
  to go: the quiet text), 8, the path; at the right New tab, Search, the view, Details and
  the three dots ("Menu"). Bare: 8% when pointed at, 12% when on.
  - New tab (owner, 2026-12-26; the designs have none here): the plus, always there, also with
    one tab; it does what Ctrl+T does. Its place, first of the right's things, is a PROPOSAL:
    it is the first to go behind the three dots when the window gets narrow (its row there is
    then the menu's "New tab"), and it is away from the tab row's own plus, which stays. Not in
    the file dialog.
  - The view: one button that shows the other view ("Show as a list", "Show as icons").
  - The path: each part a button 28 high, radius 8, padding 0 8, 2 apart, a chevron 13
    between; parents 13/500 quiet, the folder you are in 13/600. From "Home", else from
    "System"; "Trash" and "Recent" by name. At most the last 4 parents, the ones before as
    one "…" (PROPOSAL). The space after it lets you type.
  - Under 720 wide only the folder's name shows.
  - Typing a path (Ctrl+L): a field in the path's place, 28 high, radius 8, the 8% fill,
    padding 0 13, the path selected (the accent at 35%). "~" and absolute paths; what is
    wrong is said in the pill and the field stays; Escape brings the parts back.
  - Searching (Ctrl+F): the same field, with a 24 x 24 cross "Stop searching" 5 from its
    end. It looks in this folder and the ones inside it.
- Places: 233 wide, on the glass, padding 0 13 13, rows 34, 1 apart, radius 8, padding
  0 10, gap 10, glyph 19, quiet; the one you are in 12% with the full ink. Home and the
  favourites, Recent; a line (1 px, 12 above and below, 10 in from the sides); System and
  the drives; Trash at the bottom. A drive's free space at the row's end, 13/400 quiet,
  "212 GB free"; in the danger colour when it is nearly full: under 10% or 10 GB free
  (PROPOSAL; the design shows 8 GB). Pointed at, or with the keyboard on it, a drive that
  can be ejected shows Eject there instead: 24 x 24, 5 from the edge, radius 6, the 8% fill.
  - A drive not opened yet says "not opened" there (PROPOSAL).
  - Under 720 wide they go behind a menu button, first in the bar, and show over the page
    (PROPOSAL: on the popover surface, as in the other apps). Ctrl+B, and "Hide places" in
    the three dots' menu, do the same at any width (PROPOSAL: the design has no button for
    it; no control may be hidden).
- The page: solid, its top left corner 13 (0 where the places are hidden), a 1 px line
  around it.
- Icons: padding 13 21 60 (8 at the top under a heading). Cells at least 153 x 136, as many as
  fit, 5 between rows; padding 13 8 8, radius 13. The picture 64; 8 to the name, two lines of
  17, centred. Folders first, then the files (by date the folders stand among the files); no
  sizes. 5 under a heading, 13 over the next one; with no headings 13 between the folders and
  the files. A picture's thumbnail within 64 x 46, radius 4, a shadow 0 1 3. Selected: 12%, no
  outline.
- List: padding 5 13 60. The header 34, padding 0 13 0 47, gap 13: Name, Modified (144),
  Size (72, at the right), quiet; the one sorted by in the full ink with its arrow, a click
  sorts. Rows 34, radius 8, padding 0 13, gap 13, picture 21 (a thumbnail 21 x 15), the name
  13/500, date and size 13/400 quiet with even figures. Narrow (a name under 199,
  PROPOSAL; 144 until 2026-12-27, when the columns were wider): the date goes first. In the Trash the column is "Deleted".
  - Dates: "Today, 14:20", "Yesterday, 21:07", "Monday, 10:55" (within the last week),
    "12 Oct, 09:14", "3 Apr 2025" in another year (PROPOSAL).
- Groups (board 94; owner, 2026-12-27), with the headings of "GROUP HEADING", in icons and in
  the list alike. They follow the sorting:
  - Date: Today, Yesterday, Earlier this week, Last week, Earlier this month, then the months
    of this year by name, then each year. The week starts on the day the clock panel's does.
    A date still to come is under Today (PROPOSAL). Newest first at first.
  - Name: Folders, Files. A to Z at first.
  - Kind: Folders, Documents, PDF documents, Pictures, Videos, Music, Archives, Programs,
    Other; in each the newest first (PROPOSAL).
  - Size: Folders, Over 1 GB, 100 MB to 1 GB, 10 to 100 MB, 1 to 10 MB, Under 1 MB. Largest
    first at first; the folders by name (PROPOSAL), their size not being known.
  - A search: This folder, then each folder in it that has something, whatever the depth. The
    Trash: the date's, by when it was deleted.
  - The other way round turns the groups round too; folders stay first, but for the date.
  - An empty group is not shown, and with one group there is no heading.
  - After midnight they are right at the next look: any input, or the window built again.
  - A new file slides in in 144 ms where the top is looked at and the date sorts; scrolled
    down, what is looked at stays in its place, at once.
  - Folding a group takes its files out of what is selected. Folded groups open again when a
    search starts or ends and when the folder is come back to; none of it is remembered.
  - The arrows go past headings and folded files. "Select all" takes its group, with Ctrl adds
    it; Ctrl+A takes everything. Both take folded files too (PROPOSAL).
- A folder starts by name with the folders first; Downloads as a list with the newest first. A
  folder whose view or sorting was once changed keeps its own; so does "Show in groups".
- Room under the files: 60, so the pill never covers the last row.
- The pill, one place for all it says: 44 high, radius 22, 13 from the bottom, centred on the
  files, padding 0 17 (5 at the right with a button), gap 13, a 1 px inner line and a shadow
  0 8 34. Buttons 34 high, radius 17, padding 0 13, the 8% fill; the danger one the danger
  colour at 16% under its text, 13/600; Cancel a cross 34 x 34. In this order: a question,
  work, what was done, what is selected; nothing to say, no pill.
  - A question: "Delete 3 items for good? This cannot be undone." Cancel, Delete. Delete for
    good and Empty Trash are the only ones. The keyboard starts on Cancel.
  - Work, only after half a second: "Copying 38 items", a bar 144 x 5, radius 3 (12%, the
    accent), "16 of 38", Cancel.
  - Done: "Moved 3 items to the Trash", Undo; it stays until something else is done.
  - An error: "There is not enough space on Archive", OK. A drive's own name may be in it, or
    an archive's ("Archives" below); another file's never.
  - The selection: "1 selected, 1.2 MB"; with folders among it "3 selected, 6 items".
  - In the Trash with nothing selected: "3 items, 11 MB", Empty Trash.
  - "Showing the first 100 000" where a folder has more (PROPOSAL).
  - Work goes on when Files is closed or behind another window: then a notification shows
    it with its bar and Cancel, and says when it is done.
- Renaming (F2): a field in the name's place, 28 high, radius 6, 2 px of the accent around
  it; only the part before the last dot is selected. Enter renames, Escape or a click
  elsewhere keeps the name.
- Empty places, centred (13 above the middle's lower half): a glyph 44, 13, 17/600, 5, 13/400
  quiet, 16, a button (34 high, radius 17, the 8% fill).
  - "Nothing here yet", "Drop files here, or make a folder.", New folder.
  - "You cannot open this folder", "It belongs to someone else."
  - "Nothing called “leese”", "Looked in Documents and its folders.", Look in all of Home.
  - PROPOSAL, not drawn: "This folder is not there", "It may have been moved or renamed.";
    the Trash "The Trash is empty", "What you delete comes here first."; Recent "Nothing
    recent", "Files you open show up here.".
  - A folder you cannot write in says nothing until it matters; what cannot be done there is
    dimmed in the menus (PROPOSAL).
- Details: 280 wide, a 1 px line at its left, padding 34 21 21; closed until it is asked for,
  remembered. The preview in a room 190 high, at most 144 wide, radius 4, shadows 0 1 2 and
  0 8 21; the name 17/600 (line 22), 21 below; type and size 13/400 quiet, 2 below; 16; then
  facts, at least 34 high, a 1 px line above each: Location, Modified, Dimensions
  (pictures), Permissions in words ("Only you can change it"), Owner. No buttons. Nothing
  selected: the folder you are in; several: the count and the size. No room beside a page
  of 377: it waits.
  - Not built: Pages (a PDF would have to be read).
- Dropping: the folder under it 12% and 2 px of the accent inside its edge; what is dragged
  at 45%. The picture at the pointer 55, with the count (when more than one) in a badge 21
  high, #15191C on white 92%, 13/600.
- Behaviour: a double click (400 ms) or Enter opens. A click on empty space selects
  nothing. Dragging on empty space draws a box (the accent at 12%, its edge at 60%:
  PROPOSAL, the snap preview's) and selects what it touches. Each folder remembers its view
  and sorting (only a keyed hash of its path is kept). Until changed there, the download
  folder is a list with the newest first, every other one icons by name (owner, 2026-12-26).
  Undo one step at a time.
  - Kept from before (all PROPOSAL): scrolling moves whole lines; at most 100 000 entries;
    thumbnails of PNG, JPEG and SVG up to 32 MiB, 256 in memory, never on the disk; Recent the
    newest 89; decimal sizes; a taken name gets the next free number; Undo keeps 34
    steps; a drag starts after 8 px, moves on one drive and copies to another (Ctrl
    copies, Shift moves); text/uri-list and x-special/gnome-copied-files on the clipboard.
  - Searching stops at 10 000 found or 200 000 looked at, does not follow links or go into
    other drives, and looks in hidden folders only while hidden files show (PROPOSAL).
- Keys: arrows, Shift and Ctrl with them, Space, Enter, Backspace (the parent), Home, End,
  Page Up and Down, Ctrl+A, C, X, V, Z, F, L, B; Ctrl+Shift+N a folder; Ctrl+H hidden
  files; F2; Delete, Shift+Delete; Alt+Left and Right; Alt+Enter Properties; the Menu key.
- Favourites (owner, 2026-12-17) are as they were but for the look: the shared GTK bookmarks
  file, Home first and fixed, at most 34; a folder that is gone stays with "Missing" at its
  end; a drag, the menu or Alt+Up and Down moves one; a folder dropped within 8 px of the
  edge between two rows is added there, in a row's middle goes into that folder. The marker:
  2 px of the accent, radius 1, as wide as the rows (207).

FILES' TABS (design 93, which wins over 87's sketch of them)

- A row only from the second tab: 38 high on the page, 5 around, no line below. A tab 28
  high, radius 8, 3 apart, at most 233 and at least 121 wide, 13 in, the name 13/500 at the
  left; narrower, the row scrolls (a fade of 55 at its right end) and the open one stays in
  sight. Open 12% and the full ink; the others quiet, 8% when pointed at. The cross on the
  open one and the one pointed at: 22 x 22, radius 6, glyph 13, 3 from the edge, 12% when
  pointed at. New tab: 28 x 28, glyph 17, 3 after the last. At most 13 tabs (PROPOSAL).
- Two with the same name say where they are: "Invoices" and, quiet, "in 2025".
- Something dragged over a tab: 8% and 2 px of the accent; after half a second it opens.
- A tab being moved: the held tab's colour, a 1 px line of 12% inside, a shadow 0 8 34; its
  place a 1 px ring of 12%. Below the row it leaves the window: let go there it gets a
  window of its own, over another Files window it joins that one.
- The files go down 38 in 144 ms when the row comes, at once with Animations off.
- A new tab opens Home, right after this one, and goes there. A folder opened in one (its
  menu, the middle button, Ctrl+Enter) opens behind. A tab keeps its folder, view, sorting,
  selection, place and history; places, Details and the clipboard are shared. Closing the
  last but one takes the row away; closing the last closes the window. A drive that goes
  takes its tabs with it; the only tab goes Home.
- A tab's menu: Duplicate, Move to its own window, Add to places; Close; Close the others.
- Keys: Ctrl+T, Ctrl+W, Ctrl+Shift+T the last closed again, Ctrl+Tab and Ctrl+Shift+Tab,
  Alt+1 to 8 and Alt+9 the last, Ctrl+Shift+Page Up and Page Down move it.
- A folder another app opens: a new tab in the Files window on the workspace you see, else a
  new window.
- PROPOSAL, not drawn: a folder another app opens that a tab shows already goes to that tab; a
  window nobody has used yet goes there itself; something dropped on a tab before it opened
  goes into its folder; Left and Right go along the tabs from a focused one; a tab being
  moved is drawn inside its window only.

FILES' MENUS AND PROPERTIES (design 88)

- Menus: "SHARED PANEL AND MENU LOOK", as a menu over a panel: 233 wide, padding 5, radius
  13, rows 34, radius 8, padding 0 10, gap 10, glyph 17, keys at the end 13/400 quiet; lines
  1 px, 5 above and below, 8 in; the count of several 25 high, 13/500 quiet. What cannot be
  done is dimmed, never left out. Submenus 199 (apps) and 178, 5 over the menu, level with
  their row. A menu opens at the pointer; arrows, Enter, Escape and the first letter work.
  - A file: Open, Open with; Cut, Copy, Rename, Compress; Move to Trash; Properties. A
    folder: Open, Open in a new tab, Add to places; the rest the same. Several: how many and
    how large, Open, Open with, Cut, Copy, Rename (dimmed), Compress, Move to Trash,
    Properties. An archive: Extract here (Enter), Extract to, Open with; the rest the same.
  - Extract to opens beside it, 178 wide: Home, Downloads, Pictures; Choose a folder (the
    file dialog).
  - Empty space and the three dots: New folder, New tab, Paste; Sort by: Name, Date, Size,
    Kind; a line; "Newest first" (sorted by date) or "Reverse order", Show in groups,
    Show hidden files, Hide places; Open in Terminal; Properties.
  - In the Trash: Put back, Delete for good (in the danger colour); Properties; on empty
    space Empty Trash.
  - A place: Open in a new tab; Move up, Move down; Remove from places. A drive: Open, Eject;
    Properties.
  - Open with: the apps that open its type with pictures of 21, "Usual" at the end of the
    usual one; Another app (every app, PROPOSAL: the submenu's rows become them). The file
    opens with it; the usual one is changed in Properties.
- Properties: a window of its own, 377 wide, that floats over Files, also in tiling, on the
  page's colour, with Sash's bar for its Close (PROPOSAL: the design draws its own header
  of 44 and corners of 21). Padding 0 21 21. A picture 89 in the middle, 13, the name 17/600,
  the type; several: three pictures of 72, turned -8, 0 and 8 degrees (PROPOSAL: not turned,
  34 apart), and "2 documents, 1 spreadsheet".
  - The shared rows (owner, 2026-12-26; until then 39 and 44 high, a line above each, the name
    quiet): Size
    (pointed at: the bytes; a folder's counts up), Location with a 24 x 24 button that
    copies it, Created, Modified, Opens with (the app and an arrow: "For every PDF", the apps,
    Another app; it changes at once, by Settings' own code), Permissions (in words, opens a
    page of its own).
  - The choices open a menu 199 wide, 8 below, its right edge on the choice's, a tick on the
    one chosen.
  - Permissions: Back, 34 high, 15/600; You, Your group, Everyone else: "Can change it",
    "Can only read it", "No access"; "Can run as a program" with a switch, "For scripts and
    apps you trust"; for a folder "Do the same for everything inside". It changes at once
    and can be undone. What is not yours shows its choices dimmed.

ARCHIVES (design 88; owner, 2026-12-25)

- Files makes .zip, .tar.xz and .7z and opens those and .tar, .txz, .tar.gz, .tgz and .gz
  (owner, 2026-12-26: the gzip kinds are only opened). A double click, Enter
  or Extract here takes one apart beside itself: one thing inside comes out as it is,
  several in one folder named as the archive. A taken name gets a number, nothing is ever
  replaced, and the archive stays. What came out is selected; Undo moves it to the Trash.
- Dialogs are in the window, over it: the window under the bar 45% darker and waiting (88
  darkens the bar too; "Every app alike"); 377 wide, in the middle, right under the bar,
  padding 21, radius 21, the popover surface, a 1 px inner line, a shadow 0 13 55 of 50%
  black (none on the bar); higher than the window it scrolls. The title 17/600 (22), 3, a line 13/18 quiet, 16. Buttons 34 high, radius 8, padding 0 16, 8
  apart, at the right, 21 above; one that cannot be pressed yet as in "STATES" (45% until
  2026-12-27). Escape cancels, Enter
  is the accent button.
  - Compress: what goes in and how large ("Lease agreement.pdf, 1.2 MB"); the name, filled in
    and selected, in a field 39 high (radius 8, the 8% fill, padding 0 5 0 13, 2 px of the
    accent while typed in) with the kind at its end (29 high, radius 6, padding 0 8, an arrow
    13). The kinds' menu 233 wide, 10 below, its right edge on the field's: .zip "Opens
    everywhere", .tar.xz "Smaller, for Linux", .7z "Smaller, lockable".
  - A name that is there: the danger colour around the field and "There is already one with
    that name here." 8 below. PROPOSAL: the name filled in is a free one ("Notes 2"); several
    things are named after their folder; "That name cannot be used.".
  - Lock with a password: a row 44 high with a switch (disabled for .tar.xz, which has no lock);
    on, a field with an eye 29 x 29 (glyph 17) that shows the password, and "If you forget
    it, nobody can open the archive.".
  - Locked: "Tax papers.7z is locked", "Nothing is written until the password is right.", the
    field; Cancel, Extract. A wrong one: the field is emptied, "That password didn’t work. Try
    again.", Extract disabled until something is typed.
  - Damaged: "This archive is damaged", "Scans 2025.zip ends too early. What was written so far
    has been removed. Downloading it again usually helps.", OK. PROPOSAL, in the same form:
    not enough space, an archive that tries to write outside its folder, one with too much in
    it, one packed in a way Files does not know.
- The pill: "Extracting Scans 2025.zip", its bar, "62 of 148 MB", the cross; "Extracted Scans
  2025.zip", Undo ("Making Notes.zip", "Made Notes.zip": PROPOSAL). PROPOSAL: what was not
  made is said, "Extracted Things.tar, 2 items left out".
- Files closed or behind: the notification says the same, "62 of 148 MB, about 10 seconds
  left" (after 3 s, in steps of 5 s, then minutes: PROPOSAL); at the end "Extracted Scans
  2025.zip", "In Documents", Show in Files.
  - Several that differ: "Not the same for all". Escape closes.
- PROPOSAL, not drawn: Right opens Open with, Left closes it; a menu opened with the keyboard
  starts on its first row; Open and Open with take at most 13 items; Home's menu dims Move
  and Remove; a drive with no folder open yet has its Properties dimmed, a whole drive says
  what is free instead of a size; more than 21 pieces in a menu scroll at 13 rows; up to 8
  Properties windows (the oldest goes); "Only its owner can change this." under what is not
  yours; no page counts and no administrator's password for what is not yours.

FILE DIALOG (PROPOSAL, owner 2026-12-17, docs/file-chooser-investigation.md; step C1
as built; logical px at 1x)

- "As Files'" below means Files as it was in mockup 15, which the dialog keeps (the design
  87 of the window does not draw it): DM Sans; the toolbar 55 with buttons 34 x 34, radius 8,
  white 8%, glyph 17, the chosen view white 12% with a 1 px inner outline; the path in a
  field 34 high, radius 8, white 8%, padding 0 13, parents 13/400, the folder 13/600; the
  sidebar 233 with padding 5 10 13 13, headers 13/600, rows 34, glyph 17; grid cells 134, the
  icon 64, headings 13/600 with counts; list rows 34, the picture 21, dates 170, sizes 90.
- Files' window in the dialog role, under Sash's bar (option A; the title is the
  app's, as client text). 987 x 610, at least 610 x 377 (PROPOSAL). Window glass as
  Files (radius 13; the glass-off surface without blur).
- C1 (a minimal Open, until C2 brings Files' sidebar, list and path bar): the
  toolbar as Files' (55 high, padding 0 13, gap 8, a hairline below) with a parent
  folder button (34 x 34, radius 8, white 8%, glyph 17, 62% when there is no parent)
  and the folder's path (13, the label style; under the home folder it starts with
  `~`, as Files' path bar). The list: rows 34 high, radius 8, a symbol 21 (folder or
  file) and the name (13), folders first, hidden files left out; the selected row
  the selected overlay. In folder mode only folders show.
- Footer 55 high (PROPOSAL), a hairline above, padding 0 21, gap 8: at the right
  Cancel (a button 34 high) and the accent button (the app's label, else "Open", or
  "Select" in folder mode), disabled while nothing is chosen. C2 adds the filter
  picker on the left and, for Save, the name field.
- Keys: Up, Down, Home, End move the selection; Enter opens a folder or chooses a
  file; Backspace goes up; Escape cancels. A double click opens or chooses.
- C2 (owner 2026-12-18, as built; Files' values unless marked PROPOSAL): the toolbar
  as Files' (back, forward, the parent folder, the path bar with crumbs, typed with a
  click or Ctrl+L as Files' path field, the search field on Search or Ctrl+F, then
  Search, "Show hidden files" (the Eye glyph; chosen: white 12% with the focused
  outline, as Files' chosen view button; PROPOSAL), List view and Grid view). The
  sidebar as Files' (233 wide, "Favourites": Home, the bookmarks' folders, Recent;
  "Devices": System and the mounted drives with the removable glyph; no Trash, no usage
  bar, no "Missing" rows: a favourite that is not there is left out). The content as
  Files' list (rows 34, symbol 21, modified 170 and size 90 columns, no sort header:
  PROPOSAL) and grid (cells 134 at least, icon 64, two name lines, the "Folders" and
  "Files" headings with their counts); the page colour with a hairline on its left,
  padding 8 (8 13 in the grid: PROPOSAL, the list's 8 above and below).
- Footer (PROPOSAL): at the left the file type picker (Settings' dropdown, 233 wide,
  named "File type"; its menu the dropdown's menu over the window), a message after it
  at the secondary level when a typed path is not there; at the right Cancel and the
  accent button. With the app's choices, a row 55 high above the footer, padding 0 21,
  gap 21: a checkbox (Settings' checkbox) for a boolean choice, else its label (13/500)
  and a dropdown 144 wide (Files' smallest menu, PROPOSAL), gap 8.
- C3, Save and SaveFiles (owner 2026-12-18, as built; PROPOSAL unless noted):
  - Save's footer starts with the label "Name" (13/500) and the name field (the compact
    field, 34 high, 233 wide like the filter picker, named "Name"), then the file type
    picker, the message, Cancel and the accent button ("Save" unless the app gives its
    label). The field opens with the keyboard in it and the name without its extension
    selected (the selection as Files' path field: the accent at 35%, the text's line
    high; the caret at its end); typing replaces only that part. A name without an
    extension (or starting with its only dot) is selected whole.
  - Reasons in the footer's message (secondary level): "Type a name"; `"." and ".."
    cannot be names`; `A name cannot contain "/"`; "A name cannot contain a null
    character"; "The name is too long (at most 255 bytes)"; "A folder has this name";
    for SaveFiles "No free name was found in this folder"; "Too many files or too long
    a path to answer".
  - "Replace <name>?" (the only question): Settings' dialog card (440 wide, title
    21/600, the message 13 at the secondary level) over the window, the message "A file
    with this name is already in this folder. Replacing it writes over its contents.",
    Cancel (plain) and Replace (the danger tone: the danger colour at 16% with danger
    text, as Settings' Forget); the keyboard starts on Cancel.
  - SaveFiles: folders only; at the footer's left "N files to save" ("1 file to save")
    at the secondary level. A taken name becomes "stem (2).ext", then (3) and so on up
    to (9999) ("name (2)" with no extension; the number before the last dot), as the
    screenshots' " (2)"; the stem is shortened to keep 255 bytes.
  - New folder (Save, SaveFiles and folder mode): a toolbar button after the parent
    folder (34 x 34, the Plus glyph 17, named "New folder"; 62% where there is no folder
    to make it in). It shows a row at the top of the folder (34 high and 8 below,
    padding 0 13, gap 13): the folder symbol 21 and the compact field 233 wide, named
    "New folder name", holding a free name ("New folder", else "New folder 2" as Files)
    selected. Enter makes it (a failure: its reason in the footer, Files' texts such as
    "That name is already taken"); Escape takes the row away.

SOFTWARE (owner, 2026-12-22, from the designs 62, 64 and 65; logical px at 1x;
replaces the mockup 16)

The window: 1500 x 978. Its things are in the window's bar ("WINDOW BAR"; owner, 2026-12-25,
from the designs' new versions, superseding the 55 row under it). DM Sans. Type: page and app names 34/600, section headings
21/600, app names in rows 17/600, reading text 17/400, everything small 13/400.
- The bar: Show sidebar while it is not beside the page, back, forward; the search field in
  the middle, "Search apps and games", 420 wide, 340 in a window under 900. With no room for
  it Search is a button, and the field has the bar while it is used, "Close search" at the
  right (Escape; PROPOSAL). Its menu (PROPOSAL; the designs draw no three dots here): Check
  for updates (Ctrl+R); Hide sidebar. Typing opens a list 3 below the field, under
  the bar (the design lets it lie 4 over the bar's foot): the popover surface, radius 13,
  padding 5, apps in rows of 55 (icon 34), words in rows of 34.
- Dialogs and the large pictures darken the window under the bar, not the bar (PROPOSAL).
- Sidebar 233, padding 13 10 13 13, rows 34, radius 8, gap 10, glyph 17, label 13/500,
  counts 13/400 at the tertiary token, the selected row the overlay at 12%: Discover,
  Installed, Updates; "Categories": Create, Work, Play, Develop, Internet, Listen and
  watch, Utilities; at the bottom "Apps come from Flathub".
- Pages: padding 29 34, 17 at the sides when narrow; at most 1198 wide, centred
  (PROPOSAL). A section heading has 34 above and 8 below, and "See all" in the accent.
- An app's row: 81 high, icon 55, gap 13, the name, the summary at 62% on at most two
  lines, the button 81 x 29; a hairline between rows; columns 34 apart: three, two under
  1300, one under 900 (the window's width). A list shows 60 and "Show more" (PROPOSAL).
- The button: Install (accent), Waiting, "40%" filling as it downloads (a press
  cancels), Open (the overlay), Update (accent 20%), Retry.
- An app's own colour is the catalogue's brand colour for the appearance (data, not a
  token); with none, the raised surface. On it: white where that reaches 4.5:1, else
  #15191C (PROPOSAL: black for the few colours where both fall just short); quieter lines
  82% while they reach 4.5:1, else the same as the text; the button is the text's colour
  with the other one on it; an installed app's Open is the text's colour at 16%
  (PROPOSAL: the other colour at 16% where the label would fall under 4.5:1).
- The big feature: 343 high (300 narrow), radius 21; the text 44 from the left, 411 wide:
  icon 72, the name, the summary, the button 44 high. Its picture 700 x 438, 44 from the
  top, running 34 past the right edge, radius 13, a white 10% ring, shadows 0 2 5 black
  20% and 0 21 34 black 28%; none narrow. Flathub's app of the day when online; offline,
  or when that app has no colour of its own, the newest release that has one.
- Tiles: 694 and 484 wide, 343 high (424 on a category page), 21 apart, radius 21; the
  header 21 from the edges with icon 44; the pictures 600 wide at 47 and 420 wide at 32,
  89 from the top, running out of the bottom. Without pictures only the header shows.
- A category: its name and a segmented choice (Create: All, Drawing, Photos, Video, 3D),
  two tiles, "All apps". New and updated: grouped by when. A maker's page: their apps, the
  first one as a feature when it has a colour, and similar apps.
- Search: "24 apps for "photo"", Best match, Most rated, Newest or Name; the best match in a band 280
  high (icon 89, text 480 wide, pictures 430 wide at 560 and 1011, 34 from the top) when it
  has pictures, then rows. Nothing found: "Did you mean", and apps that do the same work.
- The app page: a band 233 high in the app's colour, edge to edge, padding 44, icon 144,
  gap 29, the name, the summary, the maker and Verified, the buttons 44 high. A row of
  facts (rating, size, version, files, licence). Screenshots 350 high, radius 13, 21 apart,
  with a round 44 arrow (#15191C at 88%) that moves them; one the other way when moved
  (PROPOSAL). About and what is new on the left, "What it can reach" 386 wide, 55 apart;
  ratings (the average 55/600 in 280) beside four reviews; "More like this".
- Large screenshots: 1200 x 750 over #080A0C at 86%, thumbnails 97 x 61; the arrow keys
  move, Escape closes.
- Ratings and reviews: the bars in a left column of 300; a press on a row shows only those;
  Newest first, Best first, Worst first.
- What it can reach: the shared rows, at most 620 wide (820 until 2026-12-26), with switches, then what it asks for every time,
  and "Back to how it came". "Change" on the app page leads there (PROPOSAL).
- Installed: icon 44 in rows of 60; columns 130, 110, 140, 123; the row's menu 208 wide
  with rows of 34; "Shared parts that nothing uses any more" with Clean up.
- Updates: rows with icon 72 and what changed; Stop while they run; "Updated earlier" in
  the shared rows with a picture of 28 (rows of 60 with icon 34 until 2026-12-26).
- Dialogs: 440 wide, padding 26, radius 21: an app that can open every file asks before it
  is installed; Remove, with "Also delete its data" (its size is not shown); too little
  space ("Show large apps", PROPOSAL, for the design's "Show large files"); restarting an
  app after an update asks first (PROPOSAL).
- The first start: the page's shapes in white 8% while the list is fetched. With no list and
  no connection: "No connection", "Show installed apps", "Try again".
- Online (while `software.online` is on; off, nothing is fetched or drawn): ratings, reviews,
  screenshots and the app of the day. Stars: dark #E8B04B; light #9A6700 (PROPOSAL).
- A row's menu: Show details, What it can reach, "Pin to the dock" (left out once the app is
  pinned: PROPOSAL), Remove.
- "Update apps by themselves" under "Updated earlier" (and on "Everything is up to date":
  PROPOSAL): a shared row (until 2026-12-26 a hairline above, 16 above and below, the title
  13/600), "When you are on Wi-Fi or a cable and the app is closed.", the switch. Off at first.
- An install that ends after the window was closed: a notification with the app's icon and
  name, "Installed and ready to open", and Open (PROPOSAL; the design only shows none).

TEXT EDITOR (owner, 2026-12-14, from the design 17 "Text editor (Markdown and
config)"; logical px at 1x)

- The window: 1500 x 938 (the compositor fits it to the output), the glass (as
  Settings: tint #15191C at 82%, blur 55, saturation 110%), radius 13 and the outline
  (sash-wm's). Its title is "<file> – Text Editor".
- In the window's bar ("WINDOW BAR"; design 15, owner, 2026-12-25), nothing under it: the
  tabs, then New tab (Ctrl+T); at the right Find, the sidebar's toggle (both white 12% while
  on) and the three dots.
  - The tab under the pointer has its cross too (owner, 2026-12-15); closing another tab
    keeps the shown one, and a tab with changes asks first. "Untitled" for a new text.
  - Tabs that do not fit are the menu's first rows ("Not saved" at the end of the row); the
    wheel over the bar moves the tabs a tab a notch, Ctrl+Tab brings the one it shows into
    the bar.
  - The menu: New tab, New window, Open; Save, Save as; Close tab, Close window.
- The text, on the page token, a hairline on its left (when the sidebar shows):
  - JetBrains Mono 14 px (weight 400; bold 700), lines 23 high, 16 above the first
    line; the gutter 55 wide, the numbers right-aligned 16 before the text, 13 px in
    the tertiary token (the design's 58%, drawn at the tertiary token as in Files,
    PROPOSAL); the caret's line number in the text token and the caret's line the
    overlay at 8%.
  - The caret: 2 x 17, the accent, centred on the line.
  - A selection: the accent at 35%.
  - A tab stop is 4 columns (or what the file uses); a character wider than a cell
    (CJK, emoji) takes two cells (PROPOSAL).
  - Lines are not wrapped: a line longer than the view scrolls sideways (PROPOSAL; a
    scroll bar is not drawn, the wheel with Shift scrolls sideways).
- Highlighting (the design's colours; light PROPOSAL, sash-theme's `code`):
  - Markdown: heading marks (`#`, `##`) in the accent and the heading bold (700);
    list marks (`-`, `*`, `1.`) in the accent; `**` marks at the tertiary token with
    the text between bold; `[ ]` in amber, `[x]` in green; inline code in amber on
    white 8% (radius 4, padding 1 4); a link's text in the accent, underlined, its
    brackets and target at the tertiary token; a fenced code block's lines on white
    4% (the design's 3.5%; whole percent) across the line, its fences at the
    tertiary token, the block highlighted as its language when named (TOML, JSON,
    INI, shell).
  - TOML and INI-like files: comments at the tertiary token; table headers in purple
    #A78BFA, bold; keys in blue #6EA8FE; strings in green #7BD389; numbers and
    booleans in amber #E8B04B. JSON: keys blue, strings green, numbers and
    true/false/null amber. Shell: comments, strings green, variables blue, keywords
    purple (PROPOSAL).
  - Light (PROPOSAL): purple #6D28D9, blue #0550AE, green #116329, amber #7D4E00 (darker than the star's #9A6700, which is under 4.5:1 on the current line),
    the accent; the current match's text white.
- Find (Ctrl+F or the Find button): a bar at the text's top right (21 from the right,
  13 from the top), 44 high, radius 13, the raised token, a ring white 14% and a
  shadow 0 8 21 black 35% (drawn as the ring only, no shadows yet): a magnifier 15
  at 62%, 5 to the query field (170 wide, 13 px, its caret 1 x 15 in the text token),
  "2 of 3" 13 px at 62% (5 before the divider), a divider 1 x 21 in the hairline
  token, previous and next (28 x 28, radius 6, chevrons 15 at a 2 stroke at 62%), and
  "Replace" (since 2026-12-27 the shared buttons, 34 high; until then 28 high, radius 6, the
  overlay at 8%, padding 0 10, 13 px at 62%).
  Every match on amber 32% with a 1 px edge of amber 60% (radius 3); the current
  match solid amber with dark text #1A1200. Replace (PROPOSAL, not in the design):
  a second row under the first in the same bar: the replacement field, "Replace" and
  "All".
- The status bar, 34 high, a hairline above, padding 0 21, 13 px at 62% (secondary),
  gap 21: on the left "Ln 16, Col 58" and "128 words" ("7 selected" while text is
  selected); on the right the language ("Markdown", "TOML", "JSON", "INI", "Shell",
  "Plain text"), "UTF-8", "LF" or "CRLF", and "Spaces: 4" or "Tabs".
- The menu (PROPOSAL: the design shows its button only): New tab, New window, Open…,
  Save, Save as…, Show sidebar or Hide sidebar, Close tab, Close window; in sash-ui's
  menu style.
- Messages and asking (PROPOSAL, in the page as Files and Software do): "Save
  changes to shell.md?" with Save, Don't save and Cancel; a file that is not opened
  ("shell.md is not text", "shell.md is larger than 16 MB", "shell.md could not be
  read"); a file changed on disk before saving ("shell.md changed on disk since it
  was opened. Save over it?" with Save over and Cancel); Save as and Open: a name
  field over the page (there is no file picker yet).
- X2 (built 2026-12-15): the sidebar 233 wide, padding 5 10 13 13: "Folder" (13/600 at the
  tertiary token, padding 8 10 6) and the folder's tree (rows 29 high, radius 8,
  padding 0 10 0 5, gap 8, a chevron 13 at a 2.2 stroke, folder and file glyphs 15,
  names 13/500 at 62%; the open file the overlay at 12% and the text token; children
  16 further in); "Outline" (padding 16 10 6) and the Markdown headings (rows 29,
  13 px, gap 10, a 3 x 15 bar of radius 2, the accent for the caret's heading in
  600 at the text token, the others 400 at 62%; level 2 13 further in). The minimap
  89 wide, a hairline on its left, padding 16 13: a bar 2 high and 3 apart per line,
  as long as the line, white 34%; the lines in view under the overlay at 8%. A colour
  written as a hex string gets a swatch 11 x 11 (radius 3, ring white 30%) 5 before
  it.
- X2 as built, the choices the design leaves open (all PROPOSAL):
  - The sidebar shows in a new window; Ctrl+B or its button hides it. The tree starts
    at the shown file's folder (the home folder for a new text), opened one level;
    hidden files are left out, folders first, names sorted without case; at most 500
    entries a folder and 4000 rows. Each section scrolls by rows with the wheel over
    it, and with the arrows past its first or last row shown; each section is one Tab
    stop with the arrows inside. When both do not fit, the outline gets at least half
    the rows.
  - The outline: Markdown headings of levels 1 to 3 (level 3 26 further in), never
    inside a fenced block; TOML and INI tables (`[x]` level 1, `[[x]]` level 2). At
    most 1000 headings, kept up to date while typing in files up to 512 KiB (larger:
    at opening and saving).
  - The minimap: a bar's length is the line's cells / 80 x 63 (the inner width),
    at most 63; the overlay over the lines in view padded 8 above and below; a long
    file moves with the scroll so the view's lines stay on it. A press or a drag
    centres the text on the line there. Not drawn when the text would keep less than
    480. Light: the text token at 34%; the swatch ring the text token at 30%.
  - A swatch takes two cells, before a string that starts with the colour (`"#5EC4BE"`)
    or before the colour (in code); 3, 4, 6 or 8 hex digits; at most 32 a line. The
    caret and clicks skip it (a click on it goes before it).
  - Keys: Ctrl+T new tab, Ctrl+W close tab, Ctrl+Shift+W close window, Ctrl+Tab and
    Ctrl+Page Down next tab, Ctrl+Shift+Tab and Ctrl+Page Up previous (from anywhere
    in the window, as Files), Ctrl+B the sidebar, F6 moves the keyboard between the
    text, the top row and the sidebar. (X1's "Ctrl+Tab leaves the text" is replaced
    by F6.)
  - Closing a window with unsaved tabs asks for each in turn (Save, Don't save,
    Cancel); Cancel keeps the window and every tab left. While a question is up no
    other tab shows (tabs, "+", the sidebar and the tab keys wait); a file sent from
    the shell or Files calls the question off (as Cancel) and shows.
  - A file opened from the shell, Files or the sidebar opens in a new tab of the
    window last used, in the shown tab when that is an empty text never touched, or
    shows its tab when it is open already. New window (Ctrl+N) is a window.

LOCK SCREEN (owner, 2026-12-14, from the mockup 18 "Lock screen (idle)", drawn at
5120 x 1440; logical px at 1x)

The idle state (the clock alone; owner: after 15 s with no input the password field
and the rest hide, any key or click shows them again):
- Background: the user's wallpaper, cover, with no scrim (owner, 2026-12-14: the
  mockup's top and bottom darkening is removed; the text shadows carry the contrast).
  Owner, 2026-12-16 (mockup 46, "Lock screen" settings; the lock preset decides):
  - The picture: "Same as wallpaper" (the desktop's), "A plain colour", "Pictures
    from a folder" ("A new one each time it locks") or one picture of its own.
  - The plain colours (PROPOSAL; sash-theme's LOCK_COLOUR_*, each under the lock
    screen's text at 4.5:1 or more): Dark #101316, Graphite #2B3138, Teal #0F3B3A,
    Blue #14284A, Plum #2E2142, Ember #45261A. Dark is the first.
  - A folder (PROPOSAL): its own picture files only (not its subfolders, not hidden
    files; .png, .jpg, .jpeg and .svg in any case, read by the wallpaper loader with
    its caps), in name order, at most 1000; each lock shows the next, and over again.
    Where it is in the folder is kept in memory only (a new session starts at the
    first). The next picture is made after an unlock, so locking never waits.
  - "Blur the picture": a slider from Off to 55 px (the mockup: 34 px at 62% of the
    track); its stops (PROPOSAL) Off, 13, 21, 34, 55. The blur is CSS blur(): the
    value is the sigma, in logical px. The glass samples the blurred picture.
- Date and time, centred, the block's top 110 from the top: the date 21/600 white 88%
  ("Saturday 7 November"); 5 below it the time 144/600, line height 1, letter spacing
  -2, white 92%, tabular figures (the clock setting decides 24 or 12 hours). Text
  shadow 0 2 21 black 35% on all text drawn straight on the wallpaper.
- The clock's place (owner, 2026-12-16, mockup 46: "Clock position" Top, Middle,
  Bottom left; "Show the date" on or off; the lock preset decides). Without the date
  the time takes the date's place (the time's top 110 from the top at Top).
  - Top: as above.
  - Middle: centred; the time's top at 3/8 of the screen's height (the mockup: 540
    of 1440), but never closer than 34 to the bottom block, nor higher than at Top
    (PROPOSAL: the rule for other heights).
  - Bottom left: left-aligned, 110 from the left, the time's bottom 89 from the bottom
    (the mockup's left 110, bottom 89), the date above it as at Top. The avatar then
    sits centred above the password field's line, 13 above it (as every mockup draws
    it; PROPOSAL: the place), in both views, and the bottom-left corner is empty. The
    left place of widgets shows only clear of the clock: starting 55 or more to its
    right, or ending 13 or more above it (PROPOSAL); otherwise it is left out on that
    screen (at 1920 x 1080 with the date, and 2560 x 1440: left out; 3440 and 5120
    wide: shown).
  - The clock never moves between the views (the motion rule below).
- Top right, 34 from the right and 29 from the top, gap 21, white 96%: the keyboard
  layout 13/600 ("EN"), then the Wi-Fi and volume glyphs 19 at a 1.8 stroke (status
  only; nothing opens).
- The bottom block, centred, 76 from the bottom: the notification cards, the centre
  place's widget, a 55 space, the hint. (Owner, 2026-12-15: no account name; the
  avatar moved to the bottom left corner, below.)
- Notifications (owner, 2026-12-16, mockup 46 "Notifications"; the lock preset
  decides): "Count only" ("Just how many are waiting", the cards below; the default)
  or "Hide" ("Nothing until you unlock": no cards, no room kept for them). "Show in
  full" (who it is from and what it says) is not built: the lock screen never shows a
  notification's text (CLAUDE.md, "Session lock and lock screen").
  - A card: 377 x 55, radius 17, rgba(21, 25, 28, 0.5) over blur 34 at saturation
    140%, an inner 1 px edge white 14% (owner, 2026-12-14: the export with the media
    card; was white 16% over blur 21, edge 20%); padding 0 16 0 10, gap 13; the app icon 34; two lines 13/600
    (the app) and 13/400 white 78% (what is new); on the right the time 13 white 62%.
    Cards 8 apart.
  - The avatar 55, a circle with a 160-degree gradient #2B3138 to #101316, an inner
    1 px edge white 16%, shadow 0 8 21 black 35%, the initial 22/600 white 96%. Owner,
    2026-12-15: it sits in the bottom left corner, in the band under the block (76
    high), 34 from the left, level with the power buttons (PROPOSAL: the place);
    in both views. With the clock in the bottom left it sits centred above the
    field's line instead (above).
  - The user name: not shown (owner, 2026-12-15).
  - The hint 13/400 white 78%: "Press any key to unlock", centred on the password
    field's line (13 below the 55 space, a 34 row), so the field comes in where it was;
    the message line's room under it stays empty (owner, 2026-12-15: waking moves
    nothing; the block sits 26 higher than the mockup's idle place).
- The widgets in three places (owner, 2026-12-16, mockup 47 "Lock screen widgets";
  they replace the one row of 6 cells of 2026-12-15): a band 1631 wide, centred, its
  bottom level with the centre widget's bottom:
  - Cells 182 x 156, 13 apart; places 55 apart.
  - The left and right places: 3 x 2 cells each (572 x 325); the left from 0, the
    right from 1059 in the band. A widget there is 1 x 1, 1 x 2, 1 x 3, 2 x 1 or 2 x 2
    (rows x columns, as the mockup labels them: a 1 x 3 is one row of three cells,
    572 x 156; a 2 x 2 is 377 x 325).
  - The centre place: one widget 2 cells wide, one row (377 x 156, the media card's
    size), under the notification cards (8 apart), at 627 in the band; the cards stack
    above it.
  - A side place shows its lower row level with the centre's widget; its upper row only
    when a widget uses it (then the place is 325 high and the block above it does not
    move: the band grows upwards, beside the cards).
  - Widgets never overlap; an empty side keeps its width, so the centre stays centred.
  - A screen too narrow for the band inside the 34 side margins shows the centre place
    only; a preset still in the old row's form shows there as the old row did (centred
    on its cells, from the right until it fits), so nothing it showed goes (PROPOSAL).
    The old row's presets are moved into the places: a 2-cell widget
    on the middle cells goes to the centre; the others go to the side their middle
    lies on, on the lower row nearest the centre, then further out, then the upper
    row, then the other side.
  - A widget's look: the values below; a widget 2 rows high keeps its content at the
    top and its buttons or lower lines at the bottom (PROPOSAL).
  - "Start over" (mockup 47) puts back the music widget in the centre and nothing else.
  - Music (MPRIS, the media card): 2 x 1 is the media card; 3 x 1 the same, wider; a
    card with no time row keeps the 156 height, the buttons at the bottom. 1 x 1
    (PROPOSAL): padding as the card's, the art 44 (radius 13) and the player's icon 21
    at the right, 8 below the title 13/600 and the artist 13/400 white 78%, the buttons
    at the bottom (gap 8). It shows while something plays; one per preset.
  - Calendar (K2, PROPOSAL): the card's glass, radius and padding. 1 x 1: the weekday
    13/600 white 78%, the day 55/600 white 92%, the month 13/400 white 78%. 2 x 1: that
    block 110 wide, then 21 on, this month: its name 13/600 white 92% (17 high),
    Monday to Sunday's initials 12/400 white 62%, the days 12/400 white 92%, rows 16
    high; today inside a 20 x 16 ring of 1 px white 92% (a shape, not colour alone).
    3 x 1: the next month beside it, 21 on. Weeks start on Monday (as the dock's
    calendar). One per preset; it turns at midnight.
  - World clock (K2, PROPOSAL): the card's glass, radius and padding; one city a cell
    (columns 13 apart), the preset's first 1 to 3 cities: the city 13/600 white 92%
    at the top; at the bottom the time 28/600 white 92% (the 24-hour setting decides
    its form) and "Today, +1 h" ("Yesterday", "Tomorrow"; "Same time"; "+5 h 30 min")
    13/400 white 78%, the difference from this computer's zone. A zone with no file
    shows "–" and "Not known here". New clocks start with London, New York and Tokyo.
    One per preset.
  - Settings' editor draws the empty cells as plates of white 8%, radius 21 (the
    grid; PROPOSAL), the old row's or, in the new editor, every place's free cells
    (the centre's as one 377 x 156 plate); the lock screen itself never shows empty
    cells.
  - Left out for now (mockup 47): the Weather, Batteries, Timer, Notes and Photo
    widgets, and "Hide details until you unlock".
- A click on the media card works the card in both views and never brings up the
  password view (owner, 2026-12-14); a key, or a click anywhere else, does. This holds
  in every place: the music widget is the only one that takes input while locked; a
  click on another widget, or on an empty spot of a place, wakes.
- The type is DM Sans (owner, 2026-12-14), bundled (sash-text/fonts, OFL), at the sizes and weights above; its optical-size axis follows the size.
  DM Sans has no tabular figures: known limit.
- Only notifications that arrived since the lock began, one card per app (at most 3,
  the newest apps first), "N new notification(s)" and the newest's time; the icon only
  by theme name, never a notification's own picture; no cards with Do not disturb.
- Same in both appearances (white text on the wallpaper).
- The accent is the one chosen in Settings, in its dark value in both appearances (owner,
  2026-12-28). Drawn in it, here and on the login screen: the ring round what has the keyboard
  (the password field, a button), the field's caret, the button that is meant (Restart, Power
  off), and the login screen's chosen person and session. All else is white on glass.
- The media card (owner, 2026-12-14, the export with the media card; CLAUDE.md, "The
  media card"), 8 under the notification cards (or alone), the 55 space under it, in
  both views:
  - 377 wide, radius 21, padding 13 16 8 13, the cards' glass.
  - The top row 55 high, gap 13, centred: the art 55 x 55, radius 13, shadow 0 4 13
    black 35%; the title 17/600 white 92%, one line, ellipsis; the artist 13/400 white
    78%; at the top right the player's app icon 21.
  - 13 below, the time row 17 high, gap 10: the elapsed time and the length 13/400
    white 78% (tabular figures: the same known limit as the clock); between them the
    bar, 5 high, radius 3, the track white 22%, the part played white 92%. No length:
    no time row.
  - 6 below, centred, gap 21: previous (box 34, glyph 21), play or pause (box 44,
    glyph 28), next (box 34, glyph 21), white 96%, bare (sash-ui's hover and press);
    Tabler's filled player glyphs (the mockup draws a filled triangle and a stroked
    bar). A button the player cannot do is unavailable.
  - No art (none, or not a local file): the player's icon 34 centred in the art's place
    on a plate of white 8%, and none at the top right (PROPOSAL).
- A short screen (PROPOSAL): when the bottom block does not fit, the notification cards
  go first (the oldest app first), then the widgets; the clock and the password
  view always fit, measured with the password view while idle.

The active state (PROPOSAL, L2, designed from the values above; any key or click on
the idle state, back to idle after 15 s with no input, the field then emptied):
- The hint is replaced, on its own line, by a row: the password field 233 wide
  (the compact field: radius 8, glass under it as the cards', so it took the export's
  glass too), 8 apart a round Unlock
  button 34 (glass, a chevron glyph 19, white 96%). 8 below, the message line 13/400
  white 78%, 18 high: empty, "Checking…", "That password didn't work. Try again.",
  PAM's own words (pam_faillock's lockout), or "The password can't be checked here."
- The power buttons in the band under the block (76 high), 34 from the right, 13
  apart: Sleep, Restart, Power off; round 34 glass buttons with their glyphs 19.
  Restart and Power off ask first in the same band ("Restart now? Open windows
  close." with Cancel and the action, the accent button).
- Escape empties the field, then goes back to idle; it also cancels a question.

Motion of the lock screen (owner, 2026-12-14: "drops down when you lock, goes up when
you log in", the password view never appears or vanishes at once; values PROPOSAL,
from "Motion" above; with Animations off everything jumps):
- Locking: the lock screen drops in from above over the session, 233 ms, on a strong
  ease-out, cubic-bezier(0.16, 1, 0.3, 1): full speed on the first frame, then slowing
  clearly into place (owner, 2026-12-15: "the speed has like a curve", then "more
  responsive"; the curve PROPOSAL. Tried: the design's ease-out looked like one speed,
  377 ms was too slow, an ease-in-out felt late). sash-wm draws it; the session under it is frozen (no input, no
  frame callbacks) and `locked` is sent only after it is in place. Until the lock
  screen's first picture arrives the session stays shown, at most 500 ms; after that
  only the lock shows (no drop).
- Unlocking: the last picture of the lock screen rises off the top, 233 ms, the same
  curve (it leaves at once), over the session, which is live at once.
- Idle to active and back: what leaves (the hint; the field, Unlock and message line;
  the power buttons or the question) fades out in 144 ms and takes no input from the
  start; what arrives fades in, in 233 ms. Nothing moves (owner, 2026-12-15: the
  field pops up where the text was, the block above stays): the hint and the password
  view only fade, in the same place; the power buttons or the question also rise
  13 px.
- A question (Restart, Power off) opens with the focus on Cancel.

After a login (owner, 2026-12-25), over the first desktop: the same rise as at an unlock
(233 ms, the same curve). Until the desktop is ready to come, the login screen stays as it was
while the password was checked: the avatar, the name, the field with "Checking…" (owner,
2026-12-25: it was cleared at once and the clock stood alone). Then all but the picture, the
date and the time fades out in 144 ms, in place, and the display is handed over (at most 233 ms
for both, PROPOSAL). The picture then stands still until the desktop is drawn under it: at most 377 ms on the display (PROPOSAL), gone after 987 ms whatever happens
(PROPOSAL). Animations off: neither.

LOGIN SCREEN (owner, 2026-12-16: "looks like the lock screen"; 2026-12-23: "it should
look identical, use the same widgets and stuff"; sash-greeter, for
Sash's own sash-dm). It is the chosen user's lock screen
(above): the same code draws both, and with one person and one session every pixel is the
same in both views (sash-shell/tests/login_like_lock.rs). Only what is listed here is its
own.

- What it is drawn from: the user's lock preset (the widgets in their places, the world
  clock's cities, the clock's place, the date or not), their picture as the lock screen
  draws it (blurred, a plain colour, or the file), their accent, the appearance (the stand-in
  gradient without a picture), the 24-hour clock and the interface font's size, all as
  their shell shares them in /var/lib/sash/greeter/<uid>/. Nothing shared: the lock
  screen with nothing chosen.
- The first view, its hint ("Press any key to unlock"), the wake rule, the 15 s idle, the
  fades, the field, the message line and the power questions ("Restart now? Open windows
  close.") are the lock screen's, word for word. Several displays: the lock screen's clock
  view on every other display.
- The status row: the layout and Wi-Fi. No sound glyph (the sound is each session's own:
  none runs yet), no notification cards, and the music widget shows what it shows with
  nothing playing: nothing.
- The avatar: the chosen user's picture from AccountsService, else the initial.
- The user picker (PROPOSAL), only with more than one person, in the password view, 13
  right of the avatar, on its line: a glass pill 34 high (radius 17), padding 13 each side,
  the name 13/600 white 96% (the real name, else the login name), 8 to a chevron-down 13
  white 96%. Pressed, the users replace it on that line as a row of buttons 13 apart (the
  chosen one filled with the accent), like Settings' picker choices; a choice, Escape or
  the pill closes them.
- The session picker (PROPOSAL), only with more than one session: the same pill, first in
  the power row (13 before Sleep), with the session's name ("Sash", "Hyprland"). Pressed,
  the sessions replace the power row as a row of buttons, like the restart question.
- With no account, or no session, the pill says so ("No accounts", "No sessions").
- At most 8 users and 8 sessions are offered (PROPOSAL).
- The field's placeholder is PAM's question without its colon ("Password" for
  "Password:"); a visible question (a code) shows what is typed. A refusal shows PAM's own
  first words, else "That password didn't work. Try again.", as on the lock screen; with no
  login service: "The login service can't be reached." (PROPOSAL). After a session that did
  not start (or ended with an error within 10 s): "That session didn't start. Try again."
  (PROPOSAL), in the same line; the password view opens by itself for it, and it stays until
  the next try.
- Motion: the lock screen's; the pickers' choices fade and rise like the restart question.
  Leaving, the screen rises off the top as the lock screen does (233 ms, the same curve; at
  once with Animations off), over black: there is no session under it yet.

TRAY POPUP (mockup 60) (owner, 2026-12-22; "Tray: the popup for hidden icons, with
dimensions"; logical px at 1x)

- The arrow (design 76): a 15 glyph in a 21 square, radius 6, 8 before the first icon; no
  capsule. Closed: it points
  away from the dock in the secondary token (white 62%). Open: back at the dock, the text
  token (white 92%) on white 12%.
- The popup: the dock's glass, radius 21, padding 13; 8 from the dock, centred on the
  arrow, 13 from the screen edges at least. Cells 34, 8 apart, the icon 21; three to a row
  up to 9 icons, four up to 16, five beyond; as wide as its cells (six: 144 x 102).
- Hover: the toolkit's (5% and a hairline, 8% pressed), radius 8; the mockup has a plain
  8% (a hover is never only a fill).
- The label, 400 ms after the pointer rests on an icon: the name 13/500, under it the
  app's status line 13/400 at white 72%; #15191C at 86%, a 1 px line white 14%, radius 8,
  padding 5 and 10; 8 above the popup (or 8 from the dock), centred on the icon; at most
  377 of text (PROPOSAL). Light (PROPOSAL): white 86%, #1B2126 at 14% and 72%.
- The menu: the dock's menu (233 wide), 8 above the popup, centred on the icon; the app's
  rows (their names start at the edge; a place for the check only when one of them has
  one), a line, "Show in the dock" or "Hide in the popup" with the eye glyph.
- Dragging: the icon at its size under the pointer; its cell in the popup white 5%,
  radius 8; the gap in the tray 21 wide, white 12%, radius 6. An icon from the dock keeps
  its own gap open until it is over another place (PROPOSAL).
- Rearranging glides as the dock's tiles do (owner, 2026-12-22): the other icons slide out
  of the way and the dropped one from the pointer into its place, 233 ms on the motion
  curve, in the dock and in the popup; at once with Animations off.
- An overlay icon: 13, over the lower right corner of the 21.
- Motion: the popup comes and goes as sash-wm's panels do (the mockup: a fade and 8 px in
  120 ms).

VOLUME AND BRIGHTNESS INDICATOR (owner, 2026-12-15, from the mockup 23 "Volume OSD
close-up with dimensions"; logical px at 1x)

- Shown when a volume or brightness key is used. 377 x 55, radius 21, padding 0 16
  0 10, gap 13: the bar (takes the rest, 304 wide) and the value.
- Glass "as the dock" with the mockup's own values: dark: tint #15191C at 62%, track
  white 8%, muted fill white 22%; light: tint #E8ECF1 at 62%, track white 34%, muted
  fill #12161A at 16%. Blur 55, saturation 135% (the compositor's blur has one
  saturation: 110%, as the dock). Its edge and shadows: "THE EDGE OF THE GLASS" (the
  mockup's light inner edge was white 38%).
- The bar: 34 high, radius 13; the fill the accent, never narrower than 40:
  fill = 40 + level x (bar - 40). The glyph 20 at 10 from the bar's edge, on the
  on-accent text colour. Volume: two waves from 50 up, one below 50, none at 0;
  muted: the speaker with a cross in the text colour, the fill the muted fill, the
  value at 50%. Brightness: the sun.
- The value: 17/600, right-aligned in 34, the text colour (tabular figures in the
  mockup; sash-text has none).
- Place: centred on the screen, on the top layer; 8 above a bottom dock, 34 above
  the bottom edge with the dock on the left or the right. Never takes the keyboard.
- Comes in fading and rising 8 px in 120 ms; leaves 1.5 s after the last change,
  fading in 200 ms. With Animations off it appears and leaves at once.
- A scroll or a drag on the bar changes the level. With quick settings open its own
  slider moves and no indicator shows.
- Every volume key unmutes (mute toggles).

WINDOW SWITCHER (owner, 2026-12-15, from the mockup 31 "Window and workspace
switchers close-up with dimensions"; logical px at 1x)

- Alt+Tab opens it on the previous window (most recently used first; minimized
  windows included, PROPOSAL); Tab or Right forward, Shift+Tab or Left back; letting go of Alt
  switches. Let go within 120 ms: it switches without showing. Q closes the selected
  window and keeps the switcher open; Esc cancels. Pointing selects, a click
  switches; a click off the panel does nothing (PROPOSAL). No other key reaches an app while it
  is open.
- The panel: padding 21, radius 34, 322 high, as wide as its windows; glass as the
  dock (the indicator's tokens: tint at 62%, inner edge, top highlight; blur 55).
  Centred in the screen in use, on the overlay layer, never the keyboard; at least
  55 from the screen's sides (PROPOSAL).
- Each window: 8 apart, padding 8, radius 21. The preview box 233 high; the preview
  in the window's shape, at most 377 wide (wider windows are 377 wide, lower, centred
  in the box); radius 8; live, drawn by sash-wm into the rectangle the shell reports.
  One of Sash's own apps is shown whole, with its bar: the bar's tone, the app's things
  and the three buttons, never lit (a button under 4 px is left out). An ordinary
  window's own bar is not in the picture. The dock's menu shows them the same way.
  Selected: white 12% behind, a 2 px accent ring outside the preview. Not selected: a
  1 px outline (the focused-window outline token, PROPOSAL for the mockup's white 14%).
- The label 10 under the box, 21 high: the app's icon 21, 8, the title DM Sans 13/500
  (the text token selected, the secondary token not), at most the window's width
  less 40, cut with an ellipsis; centred.
- Too many to fit: previews drop to 144 high (the width cap 232), then the row
  scrolls to keep the selected one shown.
- Not built (waits for workspaces): the 1 x 233 divider after this workspace's
  windows, the other workspaces' windows with a 21 square number (and the setting to
  turn them off).

WORKSPACE SWITCHER (owner, 2026-12-15, from the mockup 31; built in W3, 2026-12-16;
the values are still to be checked again with the owner, and those marked PROPOSAL
are Claude's)

- Super+Tab opens it (hold Super, Tab moves, let go to switch); Super+1 to 9 goes
  straight to a workspace and shows it for 600 ms; Super and the scroll wheel, or a
  three-finger swipe, move between them. Super+Tab does nothing until then.
- One card per workspace, 8 apart, in an item with padding 8, radius 21 (selected:
  white 12% behind and a 2 px accent ring: where letting go takes you); a white chip
  marks where you are now. The panel: padding 21, radius 34, glass as the dock,
  centred in the screen in use.
- The card: 377 wide in the shape of the screen (106 high on 5120 x 1440), radius 8;
  inside it each window is a tile (radius 3) with its icon, in its real place.
- The label 10 under the card, 21 high: the number chip (21 square), 8, then the
  apps there ("Thunderbird, Files and 3 more"), cut off at the card edge.
- One empty workspace always waits at the end ("New workspace"); using it adds
  another; emptied workspaces close.
- Sending a window: Super+Shift+1 to 9, or dragging its tile onto another card.
- As built (PROPOSAL): Super+Tab opens it on the next workspace, Super+Shift+Tab on
  the one before; Tab, Shift+Tab and the arrows move and wrap over every card, the
  empty one at the end included; Esc cancels; let go within 120 ms (as Alt+Tab) and
  it switches without showing. Nested, where the host keeps Super, mod+Ctrl+Tab and
  mod+Ctrl+Shift+Tab stand in (held by mod). The 600 ms showing after Super+1 to 9
  takes no key and no click; Super+Tab during it holds it.
- Card (PROPOSAL): white 8% (the fill token) under the windows; each window, not
  minimized, is its live picture (drawn by sash-wm, its last picture on a hidden
  workspace) in its place, the client area under its bar (with the bar where the app fills
  it, as in the window switcher), radius 3, cropped to the
  card. This replaces the mockup's tile with the app's icon (the previews cover what
  the shell draws); icons on the tiles are not built.
- Label (PROPOSAL): the apps DM Sans 13/500 (the text token on the selected card, the
  secondary token on the others), at most two names: "Files", "Files and Mail",
  "Files, Mail and 3 more"; an empty workspace "New workspace" at the end, "Empty"
  elsewhere. The chip: where you are now the text token's fill with the on-accent
  number 13/600; the others white 8% with the secondary number.
- Too many to fit (PROPOSAL): the cards get narrower, down to 144, then the row
  scrolls to keep the selected card shown. At least 55 from the screen's sides.
- Not built: dragging a tile onto another card (Super+Shift+1 to 9 does it), the
  three-finger swipe, the window switcher's divider and other workspaces' windows (they
  need their setting first).

QUICK SETTINGS (80) (owner, 2026-12-23, "Quick settings, redesigned every state, with
dimensions"; logical px at 1x; DM Sans; sash-shell/src/popover/quick.rs and lists.rs)

It replaces the mockups 11c, 12 and 50. Glass, corners, fills, quiet text and lines are the
panel's in "SHARED PANEL AND MENU LOOK". 377 wide, padding 13, radius 26. 440 high as it
opens while something plays, 371 with nothing playing. 8 above the dock's zone, centred on
its button; beside a dock on a side, its bottom in line with the dock's; 13 from the
screen's edges, then it scrolls. Lines are 1 px, 8 above and below but for: none under the
one after Wi-Fi and Bluetooth, and 5 on Now playing's side of the two around it.

- Wi-Fi and Bluetooth: side by side, 5 apart (PROPOSAL), 55 high, radius 13. A circle of 34
  with a glyph of 19 (stroke 1.8), 8 from the left; 10; the name 13/600 over the state,
  quiet. The circle is the accent when on, else 12%. An arrow 28 wide, as tall as the row
  (chevron 15, stroke 2), opens the list; the rest of the row switches. With a cable:
  "Wired"; the row and its arrow open the Wi-Fi list. No Bluetooth in the computer: Wi-Fi
  takes the whole row. Nothing known about Wi-Fi: "Unavailable" (PROPOSAL).
- The four (Do not disturb, Dark mode, Microphone, Keep awake): 87 x 84 each; a circle of
  44 (glyph 21, stroke 1.8) 8 from the top, the name 7 under it; the accent and the text
  token when on, else 12% and quiet.
- A slider's row: 44 high, the glyph 21 at 15 from the left, 13, the slider, then either 13
  and an arrow 34 square (radius 8, chevron 15; 12% while open) or 13 of padding. The track
  5 high with round ends, the accent over 12%; the knob 17 round, white, with a 1 px line of
  black 12% and a shadow 0 1 3 of black 35%. The whole row drags it; a notch of the wheel is
  5, and with Shift the volume moves by 1; brightness always by 5 (its setting's steps). A
  click on the speaker mutes: the track goes grey and keeps its level. Nothing to control:
  the glyph and "No sound output" or "Brightness can't be changed here" (PROPOSAL).
- The volume's arrow opens the apps in place: rows 39 high, 13 apart inside, the app's icon
  21 (a click mutes; half as strong while muted), its name 13/500 in 76, a slider, the level
  in 26 at the right (a crossed speaker of 17 while muted). Six rows, then that part
  scrolls. Under them "Play on" (a heading 29 high, 13/600, quiet) and rows 34 high, radius
  8, padding 0 10: a tick of 17 in the accent at the one in use, the name, a headset's
  battery.
- With another display whose brightness can change, brightness has the same arrow: rows 39
  high from 49, the display's name in 100 ("Display 2, 27 inch": never the monitor's own
  name), a slider, the level. One not read yet says "Reading…" (PROPOSAL).
- Layout: 44 high, the glyph 21, "Layout" 13/500, then Tiled and Floating in the "SEGMENTED
  CONTROL" (owner, 2027-01-01).
- Now playing: 55 high, 8 from the left; the cover 34 (radius 8, PROPOSAL; the player's icon
  without one), 10, the title 13/600 over the artist, quiet; previous and next 17, play or
  pause 21, each in 34. Only while something plays or is paused. The lock screen's art
  keeps its own values (55, radius 13; the 1 x 1 widget 44, radius 13).
- The footer: 34 high; "All settings" with a glyph of 17, padding 0 13 0 10, gap 8; the
  battery in words, quiet, at the right ("72%, about 3 hours"), none without a battery.
  Lock and power are in the launcher only.
- Not built: opening a list as one motion (the panel takes its new height at once).
- Brightness writes (owner, 2026-12-20), PROPOSAL: a monitor driven over DDC/CI gets
  at most one write every 250 ms; the newest value wins and the last one is always
  written (the bar moves at once).

The Wi-Fi and Bluetooth lists (design 80):
- The page replaces the panel: 377 x 528 whatever it holds (less on a small screen), the
  same glass. The header and the footer stay, the middle scrolls.
- The header: 34 high, 8 apart: Back 34 square, radius 8, chevron 17; the title 17/600; the
  switch 44 x 25.
- What is connected: 55 high, padding 0 8, gap 10: the accent circle of 34, the name 13/600
  over the state ("Connected", "Battery 80%"), quiet, and Disconnect: 28 high, radius 6,
  padding 0 10, 8%.
- A part's name: 29 high, 13/600, quiet, 10 in: "Known" and "Other networks"; "Your devices"
  and "Nearby".
- A row: 39 high, radius 8, padding 0 13 0 8, gap 10; a glyph of 19 (stroke 1.75) in a box
  of 34, the name 13/500, then a lock of 15, or a quiet word ("Pair", "Not nearby", "Could
  not connect", "Not supported"), or a ring glyph of 17 and "Connecting" or "Pairing" (it
  stands still: no frames while idle). The one under the pointer 8%.
- Signal: three arcs; the ones a network lacks at 35% of the glyph's opacity; one arc from
  any signal, two from 40%, three from 70% (as the status button).
- A row opened for a password or a code: radius 13, 8%, padding 0 8 8: the row, then a field
  34 high, radius 8, an accent line of 2 inside, padding 0 5 0 10, with the eye 17 in 28;
  8; Cancel (8%) and the action (the accent; Connect, Pair, Confirm), 34 high, radius 8, 8
  apart, half each. A wrong password opens the row again with "Wrong password, try again". A
  pairing asks "Does the device show 123456?" (Cancel, Confirm), or for the PIN or the code
  (a field, Cancel, Pair), or shows "Type 123456 on the device, then Enter" (Cancel).
- The footer: "Network settings" or "Bluetooth settings", as "All settings"; each opens
  Settings at its own page.
- Switched off: two lines in the middle, 3 apart (PROPOSAL): "Wi-Fi is off" over "Turn it on
  to see networks". Nothing found yet: "Looking for networks…" or "Looking for devices…".
- Behaviour: opening the Wi-Fi page asks for a scan, the Bluetooth page starts a search
  (stopped on Back, on closing, or after 120 s); both are read again every 3 s while
  quick settings is open; rows keep the places they were first shown in while the page
  is open. A known network joins with one click; a new open network at once; a new
  secured one opens its row (Enter connects, Escape closes the row). A device of yours
  connects with one click; Pair pairs, trusts and connects. Back or Escape returns to the
  panel (the focus on the arrow); a second Escape closes it.
- Keyboard: Tab goes part to part, the arrows walk a list's rows (Tab walks the open row's
  field and buttons), and a row with the focus scrolls into view.

GALLERY (owner, 2026-12-15, from the mockup 25 "Photos app": Library, Viewer, Video,
Edit; the app is called Gallery; logical px at 1x)

The window: opens at 1500 x 978, at least 440 x 300; window glass as Files. What it does is
in the window's bar ("WINDOW BAR"; owner, 2026-12-25, from the mockup's new version,
superseding the 55 row under it).
- Colours (sash-theme `Theme::gallery`; the page, hairline, overlays, text levels and
  the accent are the theme's tokens):
  - dark: stage #0F1215, plate #111111, badge black 55% with white text, round buttons
    #15191C at 62% with an edge of white 12%, crop shade #0A0C0E at 62%, crop edge white
    90%, thirds white 35%, histogram white 34%, dial marks white 62% and white 30%,
    video controls' edge white 8%, seek track white 22%, secondary text on a picture
    white 62%
  - light: stage #E3E7EA, plate #D5DADE, badge black 55% with white text, round buttons #15191C at
    62% with an edge of white 12%, crop shade #0A0C0E at 62%, crop edge white 90%,
    thirds white 35%, histogram #1B2126 at 34%, dial marks #1B2126 at 62% and #1B2126 at
    30%, video controls' edge white 8%, seek track white 22%, secondary text on a
    picture white 62% (PROPOSAL; what is drawn over a picture keeps the dark values)
Library
- The bar: Show sidebar while it is not beside the page; the search field in the middle,
  420 wide, "Search by date, folder or file name" (a name, a folder or a date: "november",
  "2025"). At the right the thumbnail size, 142 x 28 with no plate: a zoom-out glyph 15, a
  slider 76 wide, a zoom-in glyph 15, each glyph a button 25 wide (PROPOSAL), 3 from the
  slider, 5 at the ends; five sizes, row heights 89, 120, 150, 190 and 233 (PROPOSAL; the
  mockup's rows are about 150, the middle size). Then Select (13/500, padding 0 13); while
  selecting, "Add N to Favourites" (the heart glyph) and Done (PROPOSAL: the one action on a
  selection). With no room for the field Search is a button, and the field has the bar while
  it is used, "Close search" at the right (Escape; PROPOSAL).
- Its menu (PROPOSAL): Smaller thumbnails, Larger thumbnails; Hide sidebar.
- The sidebar 233, padding 13 10 13 13: rows 34, radius 8, padding 0 10, gap 10, glyph
  17, label 13/500 (secondary; the selected row the overlay at 12% and the text
  token), the count after it in the tertiary token. Timeline (the photo glyph),
  Favourites (the heart), the header "Folders" (13/600 tertiary, padding 16 10 6), each
  watched folder (~/Pictures with the folder glyph, ~/Videos with the film glyph) and
  under it its folders by name (no glyph, padding-left 37; at most 8, PROPOSAL). At the
  bottom (padding 8 10 0, tertiary): "Watching N folders", then "Up to date" or
  "Looking for pictures..." while indexing. No "Add a folder": there is no folder picker
  (known limit).
- The page (the page token, a hairline on its left): padding 16 at the top and 34 on the
  left; the scrubber column 55 wide, 8 from the right edge, 21 from the top and bottom.
  - A day: a heading row 34 high, gap 10: the title 21/600 ("Today", "Yesterday", a
    weekday within the week, else "30 October", with the year before this year), the
    date 13 secondary ("Saturday 7 November"; a weekday alone for older days), and at
    the right "8 photos, 1 video" 13 tertiary; 8 below it; 21 after the day's last row.
  - Thumbnails in justified rows: 5 apart, radius 8, the plate under each until its
    picture is drawn (and for a video, which has none); each row filled at about the row
    height and scaled to the page's width exactly; a day's last row keeps the height
    (it is not stretched); no row is higher than half again the height.
  - On a thumbnail: a favourite's filled heart 17 in white, 8 from the top right; a
    video's badge 8 from the bottom left: 21 high, radius 11, padding 0 8 0 5, gap 4,
    the badge colour, the play glyph 13 (Tabler's filled one) and the length 13/500 in
    white ("0:24"; "Video" until it is read, and for a video GStreamer cannot read). A
    selected thumbnail (while selecting) a 2 px accent ring.
  - The scrubber: this year's months by name ("Nov") then the years before ("2025"),
    newest first, spread over the column's height (every n-th when they do not fit);
    each 21 high, padding 0 8, radius 11, 13 tertiary; the one at the top of the page
    the overlay at 12%, 13/600 in the text token. A press goes to it.
  - Empty: "No pictures yet" 21/600 and "Pictures and videos in your Pictures and
    Videos folders show here." 13 secondary, 55 from the top (PROPOSAL); "Nothing
    matches" for a search; "No favourites yet" on Favourites.
Viewer (also a picture opened from Files: its folder's pictures around it)
- The bar: back (the arrow glyph), the name 13/600 and, 8 after it, the time 13 secondary
  ("Today, 01:12", "Friday 30 October, 17:46"), padding-left 5; at the right Favourite (the
  heart; filled and on when it is one), Edit (the sliders glyph and "Edit"; a video cannot
  be edited) and Details (the pane glyph, a toggle, on at first). The name is part of what
  the window is dragged by; the time goes before the name is cut, and the name keeps 55
  (PROPOSAL). The design's Share, Rotate and Delete do not exist here.
- Its menu (PROPOSAL): Show in Files; Set as wallpaper (not for a video).
- The stage, the stage colour: the picture fitted inside it inset 21 at the sides and 42
  at the top and bottom, radius 3; the thumbnail until the whole picture is decoded.
  Previous and next: round buttons 44 (radius 22), the round button colour and edge,
  chevrons 17 in white, 34 from the stage's sides, centred; not shown before the first
  and after the last. A video: see Video below.
- The strip 89 high, the page token, a hairline above, padding 0 13 0 21, gap 13: "3 of
  2,481" 13 secondary in a 150 column; the neighbours' thumbnails 55 x 55, radius 5, 8
  apart, centred on the current one, the others at 62%, the current one with a 2 px
  accent ring (a video: the film glyph 13 in white, 3 from the bottom left); at the
  right in a 150 column, 5 apart: zoom out (34 x 34), Fit (padding 0 13), zoom in.
  Zoom steps over the fitted size: 1, 1.5, 2, 3 and 4 (PROPOSAL); a drag pans, as do
  Ctrl and the arrows (55 a press, PROPOSAL). Left and right step through the pictures.
- The details pane 300, the page token, a hairline on its left, padding 21, scrolling
  (a sash-ui scroll container): the name 17/600; "JPEG image, 8.4 MB" 13 secondary, 3
  below it. Superseded in part (owner, 2026-12-20, "a more comprehensive side panel"):
  the rows sit in sections, each only when something in it is known: since 2026-12-26 the
  shared section headings and rows (before: a tertiary header, 16 above and 6 below; rows
  34 with the label secondary); the value is cut with an ellipsis. The sections and rows:
  - File: Folder (~ for the home), Size, Type, Modified, Created (where the file
    system knows it).
  - Picture: Dimensions ("5120 x 3413"), Megapixels ("17.5 MP"), Orientation
    (the camera's tag when it is not upright: "Turned 90° clockwise", "Mirrored"), Colour
    space (sRGB, Adobe RGB, Uncalibrated).
  - Camera: Taken, Camera (make and model, the make once), Lens, Focal length,
    Aperture, Shutter, ISO, Flash (Fired, Did not fire), White balance (Auto, Manual),
    Software (those the camera wrote).
  - Location: Coordinates ("55.67610° N, 12.56997° W", text only: no map, nothing
    fetched) and Altitude ("12 m"), then a note in two lines 13 secondary, "Personal
    data: where it was taken." and "Gallery never sends it anywhere."
  - Video: Length, Dimensions, Frame rate ("29.97 fps"), Codec, Bit rate ("8.2
    Mb/s"), Container.
  - Audio: a row per track, "Track 1" and its name and detail ("English, AAC, stereo,
    48 kHz").
  - Subtitles: a row per subtitle stream ("Track 1", its name) and per subtitle file
    next to the video ("File", the file's name).
  Then (a picture) a hairline, 16, "Brightness" 13 secondary, 8, the histogram 64 high,
  radius 8, the overlay at 8% under 64 bars of the histogram colour. At the bottom, 8
  apart, "Show in Files" and "Set as wallpaper", each 34 high, radius 8, the overlay at
  8%, 13/500 centred. Show in Files asks the session's file manager to show the file
  selected (org.freedesktop.FileManager1 ShowItems, with an activation token from the
  press); Set as wallpaper is unavailable unless sash-wm started Gallery, and for a
  video. A note above them after an action ("Set as the wallpaper", "Saved as ...") 13
  secondary, 8 above the buttons.
Video (owner, 2026-12-20, from the mockup 25's video view; the viewer's bar, strip
and details pane as for a picture, Edit unavailable)
- The stage as for a picture: the video's frames fitted inside it inset 21 at the sides
  and 42 at the top and bottom, radius 3; a 16:9 plate of the plate colour until the
  first frame. A video plays when it is opened (PROPOSAL); the frames are made at the
  size shown.
- The controls over the video, centred on it, 34 above its bottom edge: 760 wide (the
  mockup's), never wider than the video less 21 each side and never narrower than 377
  (PROPOSAL), nor wider than the stage less 21 each side; 55 high, radius 21, the round
  buttons' colour (#15191C at 62%; the mockup's glass blur is left out) with a 1 px edge
  of the video controls' edge colour; padding 0 21 0 16, gap 13, items centred. In
  order: play or pause (Tabler's filled glyphs, 21), the elapsed time 13/500 in white
  ("0:40"), the seek bar (the rest of the width), the length 13/500 in the secondary
  text on a picture ("1:36"; "-:--" until it is known), mute (the volume glyph 21; the
  muted one while muted), the volume slider 76 wide (PROPOSAL: the mockup shows the
  glyph only), full screen (the arrows glyph 19). Each glyph in a 34 x 34 button, radius
  8, the hover and pressed overlays (PROPOSAL); mute and full screen are toggles.
  Unavailable controls (a video that cannot play) show their glyphs in the secondary
  text on a picture. The mockup's speed chip ("1x") is not built.
- The audio and subtitle pickers (owner, 2026-12-20; PROPOSAL, from the mockup's speed
  chip), between the volume and full screen: a 44 x 34 button (radius 8, the hover and
  pressed overlays) around a chip 36 x 21, radius 6, a 1 px edge of white 12%, 13/500
  in white. Audio, only for a video with more than one audio track: the track's
  language code in capitals ("EN"; "A2" with none), named "Audio track 2 of 3".
  Subtitles, when the video has a subtitle stream or a subtitle file next to it: "CC",
  the chip filled with the overlay at 12% while subtitles show, named "Subtitles: on"
  or "off". Each opens a menu (the shared menu, at least 233 wide, at most 8 rows
  before it scrolls) above the controls: the tracks by name with their detail
  ("Director's commentary (Danish)", "AAC, 5.1, 44.1 kHz"), the chosen one ticked;
  Subtitles starts with Off, then the streams, then the files ("English", "SubRip,
  clip.en.srt"). Up, Down, Home and End move, Enter chooses, Escape or a press beside
  it closes. The choice lasts for the session, per video. Subtitles are off at first,
  unless a stream's title calls it forced (PROPOSAL).
- A narrow bar lets go of the volume slider, then the length, then the elapsed time, so
  the seek bar keeps at least 89 (PROPOSAL).
- Subtitles over the video (PROPOSAL): the cue's lines (at most 3 shown, wrapped to the
  video's width less 42) 21/500 in white, each line on the badge colour (black 55%),
  padding 2 8, radius 6, centred 13 above the controls (in full screen too). Styling
  and positions in the file are left out: the text shows plain.
- The seek bar (sash-ui `Node::seek_track`): the track 5 high, radius 3, the seek track
  colour; the accent up to the position; the knob 13, white (the mockup's knob shadow
  is left out). A thousand steps over the length; the volume slider the same look, 0 to
  100% in steps of 5. Dragging seeks to key frames as it goes and exactly where it is
  let go.
- Keys: Space plays and pauses (unless a button has the focus), Left and Right seek 5 s
  back and on (PROPOSAL), M mutes, F switches full screen, Escape leaves full screen
  (else goes back to the library). Ctrl with the arrows, the strip and the buttons keep
  their meaning; the strip's Left and Right still walk its thumbnails.
- Full screen (PROPOSAL): the window asks the compositor for it; only the stage (the
  video fitted with no inset) and the controls show.
- A video that does not play says why over its plate, calmly: a film glyph 34 and
  "This video's format can't be played" (no decoder for it, or not a video GStreamer
  knows) or "This video couldn't be played" 17/600 in white (PROPOSAL).
- The details pane: "Video, 24.1 MB" and the sections above (File, Video, Audio,
  Subtitles), filled in as the video is read.
- Thumbnails (owner, 2026-12-20): a video's tile in the library and in the strip shows
  a frame about a tenth in (the badge and the film glyph stay on it); until it is made,
  and for a video GStreamer cannot read, the plate.
Edit
- The bar: Cancel (padding 0 13), "Edit" 13/600 and, 8 after it, the name 13 secondary
  (left out under 34: PROPOSAL); at the right Reset and "Save a copy": the accent fill,
  13/600 in the text-on-accent token (the mockup's #0B1F1E); both unavailable while
  nothing is changed. Saving makes "<name> (edited).png" next to the original, then
  "(edited 2)" and on; never over a file (PNG: docs/plan.md "Gallery"). Its menu
  (PROPOSAL): Rotate, Flip.
- The stage as the viewer's (inset 21 and 42, no radius): the edited picture, and the
  crop: the shade outside it, a 1 px edge of the crop edge colour, the thirds 1 px, and
  white corner handles 21 long and 3 thick just outside each corner. A corner is dragged
  within 21 of it; on the keyboard the crop takes the focus and the arrows move its
  bottom right corner, with Shift the top left (1% of the picture a press, PROPOSAL).
- The strip 89 high, the page token, a hairline above, centred, gap 21: Rotate (34 x 34,
  a quarter turn clockwise), the straighten dial, Flip (34 x 34, a mirror left to
  right). The dial 420 x 55: the angle 13/600 at the top ("-1.5 deg", "0 deg"); 41 marks
  1 wide across the width 8 above the bottom, one a degree from -20 to +20, every fifth
  13 high in the first dial mark colour, the rest 8 high in the second; the needle 2 x
  21, radius 1, the accent, 6 above the bottom at the angle. Half-degree steps; a drag
  or the arrow keys.
- The side pane 300, padding 21, with the shared section headings (since 2026-12-26; before,
  tertiary, 13 below and 26 or 10 above): "Crop"; since 2026-12-27 a
  dropdown over the pane's width with the five ratios, before that the ratios Free,
  Original, 1:1, 3:2, 16:9: chips 29 high, radius 8, padding 0 9, 5 apart, 13/500
  secondary on the overlay at 8%, the chosen one the overlay at 12% with an edge of
  white 14% in the text token. "Light": Exposure, Contrast, Highlights,
  Shadows; "Colour": Saturation, Warmth. Each: the name 13 and the value 13
  secondary ("+12", "-24", "0") on a row, 10 below it the slider, 16 after it. At the
  bottom "Saving makes a copy next to the original." 13 secondary (two lines).
- The centred slider (now "SLIDER", with a middle; before): the track 3 high, radius 2, the
  overlay at 12%; the accent from the middle to the knob; a mark 1 x 9 in the secondary
  token at the middle; the knob 13, white. -100 to +100, a step a press.
SYSTEM MONITOR (owner, 2026-12-15, from the mockups 26 "System monitor (processes,
details, CPU, memory)", 27 "System monitor disks, network, graphics, startup" and 28
"System monitor menus, warnings, search and alerts"; logical px at 1x)

- The window: 1500 x 978 when it opens, at least 564 x 300; radius 13; glass as Software.
  Its things are in the window's bar ("WINDOW BAR"; owner, 2026-12-25, from the mockups' new
  versions, superseding the 55 row under it).
- Colours (sash-theme's `monitor`): CPU teal #5EC4BE, memory purple #A78BFA, disks
  amber #E8B04B, network blue #6EA8FE, graphics green #7BD389 (the accent presets'
  swatches); danger pink #F2879B with text #3A0E18 (End task, Force quit, the
  warning's button); "Not responding" in amber; the warning's scrim #080A0C at 50%.
  light (PROPOSAL): CPU the light accent, memory #6D28D9, disks #7D4E00, network
  #0550AE, graphics #116329, danger #B42345 with white text, warning #7D4E00, scrim
  #080A0C at 30%. The mockup's 58% text is drawn at the tertiary token (as in the
  Text Editor).
- The bar, Processes: Show sidebar while it is not beside the page; the search field in the
  middle, 420 wide, "Search processes"; at the right All, Apps, Background; End task (the
  danger hue, 600, a cross) while a process is chosen, disabled for one that is not yours;
  the details pane's glyph button, disabled where the pane has no room. The mockup's "Mine"
  is not built: only your own processes and the system's are listed ("Everyone" is left out),
  so it would have one choice.
- The bar, the pages of charts: 1 min, 5 min, 1 hour at the right. Startup apps: the search
  field, "Search startup apps", 420 wide; "Add an app" with a plus at the right.
- With no room for the field Search is a button, and the field has the bar while it is used,
  "Close search" at the right (Escape). Ctrl+F goes to the page's search, from the charts to
  the processes'. The menu: Search processes (not on Processes); Hide sidebar; all of this
  PROPOSAL.
- Sidebar 233 wide, padding 13 10 13 13: rows 34 (radius 8, padding 0 10, gap 10,
  glyph 17, 13/500; the chosen row white 12% and the text token, the others the
  secondary token), each with its figure at the tertiary token (13/400); headers
  13/600 at the tertiary token, padding 16 10 6: Processes; "Performance": CPU,
  Memory, Disks, Network, Graphics; "System": Startup apps. At the bottom "Up 3
  days, 4 hours" and "Updated every second" (13, line 1.5, the tertiary token,
  padding 8 10 0).
- The content: the page token with a hairline on its left.
- Processes: a head 62 high (align bottom, padding 0 0 8 21, a hairline below):
  "Name" (13, secondary), then a column 124 wide per resource (padding 0 16, right
  aligned): the system total 17/600 above its name 13 (the sorted column's name in
  the text token with a chevron 13, the others secondary). Groups: "Apps" and
  "Background" 34 high (align bottom, padding 0 0 6 21), the name 13/600 and the
  count 13 tertiary, gap 8. Rows 34 with 1 between, 13 from the left, padding-left 8
  (a child row 31), the left corners radius 8: a chevron space 13, the icon 21 (an
  app's own; a background process the chip glyph 14 on a 21 tile of white 8%, radius
  5), gap 10, the name 13/500 in the text token (a background process: its friendly
  name, then its program name 13/400 tertiary). Each cell 124 x 34, padding 0 16,
  right aligned: its column's hue at an alpha of 40% x the square root of the value's
  share of the column's largest; zero shows "0" at the tertiary token. The selected
  row: the accent at 14% with a ring of it at 45%. "Show 77 more" 34 high, 55 from
  the left, 13 in the accent. Not responding: "Not responding" 13 in amber after the
  name, its cells empty.
- The details pane 340 wide, the page token, a hairline on its left, padding 21: the
  icon 55, gap 13, the name 17/600 and its state 13 (amber when not responding, else
  secondary) 2 below; a note 13, line 1.5, secondary, margin 16 0 13; Keep waiting
  and Force quit (flex; since 2026-12-27 the shared plain and danger buttons, before
  that 13/600 on white 8% and the danger fill) 21 above the charts; two chart cards (flex, gap 8, radius 8, white 8%,
  padding 10 13 0: the name 13 secondary, the figure 13/600, a chart 55 high across
  the card) 16 above the facts; facts 34 high with a hairline on top (name 13
  secondary, value 13): Process ID, User, Started, Threads, Installed from,
  Command; Priority (13 secondary, 8 above a segmented control Low, Normal, High);
  at the bottom Show in Files (34 high, white 8%, radius 8, 13/500).
- Resource pages: padding 26 34; the title 21/600 and a note 13 secondary (gap 10,
  16 below). The history card: radius 13, the raised token, a hairline ring: a head
  62 high (padding 16 21 0) with the figure 34/600 and a note 13 secondary 10 after
  it; the chart (CPU 280, memory 250, the others 200 high) under a line, with a line
  at half height (both the hairline token, PROPOSAL: the mockup's white 7% is not a
  token) and "100%" (5 from the top) and "50%" 13 at
  the tertiary token, 13 from the right; the line 2 wide in the hue, the area under it
  the hue at 34% fading to nothing at the bottom; a foot "60 seconds ago" and "Now"
  (13 tertiary, padding 8 21 10, a hairline on top); with 5 min "5 minutes ago", with 1 hour
  "1 hour ago" (PROPOSAL). The time chosen fills the width; fewer readings are drawn from the
  right edge (PROPOSAL). The choice holds for every page and the cores until the window
  closes. Five minutes are a value a second, the hour the mean of every 12 seconds. Nothing
  is read while the window is not shown: up to 5 s are filled with the next reading, a longer
  time is left empty (PROPOSAL). Disks and network: the scale is the largest rate shown, at
  least 1 MB/s.
- CPU: "Cores" 13/600 (margin 21 0 8); a tile per core 193 x 70 (radius 8, raised, a
  hairline ring, gap 8, wrapping): its number 13 secondary at 10, 7, its figure
  13/600 right 10, a chart 40 high at the bottom (line 1.5, the hue at 30%). Then the
  figures row (margin 21 0): Speed, Temperature, Load, Processes, Threads, each a name
  13 secondary over a figure 21/600 with its unit 13 secondary 5 after it, divided by
  hairlines with 21 before each. Then "Using the most CPU" (13/600) with "All
  processes" (13, the accent) and five rows 34: the icon 21, the name 150 wide 13/500,
  a bar 5 high (radius 3, track white 8%, the hue), the figure 76 wide right aligned.
- Memory: the card (padding 16 21) holds the figure "13.1 GB" 34/600 and "of 32 GB in
  use"; a bar 21 high (radius 6, gap 2 between parts): apps (the hue), system (the hue
  at 55%), cache (the hue at 22%), free (white 8%); a legend (gap 34) of dots 9
  (radius 3), the name secondary and the figure 13/600. Then the history card (250),
  "Swap" (13/600, 55 wide) with a bar 5 and "0.3 GB of 8 GB" secondary (margin-top
  21, gap 16), the figures row (Available, Cache, Swap in use, Pressure) and "Using
  the most memory".
- Disks: the history card (being written, the hue; read, the hue at 55%) and
  "Drives": a card per drive (radius 13, raised, padding 16 21, gap 13): the name
  17/600, its kind 13 secondary; a bar 8 high (radius 4, the hue; margin 16 0 8);
  "288 GB of 500 GB used" and "212 GB free" (secondary); under a hairline (margin-top
  16, padding-top 13) Writing and Reading (13 secondary over 13/600). Then "Using the
  disks most".
- Network: the history card (in, the hue; out, the hue at 55%) and "Connections": a
  card per interface (as a drive): its name, "Connected" or "No cable plugged in.",
  and In, Out, Address. Per-process figures are not readable without privileges:
  the page says so (13, tertiary, line 1.5).
- Graphics: the history card; "Video memory" (17/600, "1.9 GB of 12 GB in use"
  secondary, a bar 8 in the hue) in a card (margin-top 13); the figures row
  (Temperature, Power, Screens); "Using graphics most" where the driver reports it;
  the note "Figures for each app come from the graphics driver, and some drivers do
  not report them." (13, tertiary, line 1.5). A card that reports nothing: its
  figures "Unavailable".
- Startup apps (owner, 2026-12-26; until then a raised card with a head of 34 and icons of
  34): the section "Opens at login" and shared rows, at most 620 wide: the picture 28, the
  name over "Set by the app" or "Added by you", the switch.
- Add an app (PROPOSAL; the mockup draws only the button): a list 4 under the bar at the
  button's right edge, 377 wide, at most 377 high, the menus' surface, padding 5: a search
  field "Search apps", then rows of 34 (icon 21, gap 10, 13/500), at most 55, then "Type to
  find the others.". Only installed apps that are shown and do not start yet, as Settings
  lists them; what Sash starts itself is left out (it has no file to copy). Adding one shows
  "<App> opens when you log in" with Undo over the card, 34 high, 13 above it.
- The menu (a right click on a row, or the Menu key). Owner, 2026-12-15: it matches
  the other apps' menus (Files, the dock) instead of the mockup's 250 wide, padding 5,
  radius 13, glass: the raised surface with its hairline, opaque; padding 8; as wide
  as its content within 144 to 377; the radius by the spec rule; rows 34 (radius 8,
  padding 0 13, 13 regular) with their key at the tertiary token, 21 apart from the
  label (PROPOSAL: the content-fitted width left 8); dividers as Files' (the separator,
  margin 4 0). It opens with its top-left corner at the pointer, flipped then slid
  near the screen's edges, and from the Menu key under the selected row at its
  content's left edge. Rows: End task (Delete), Force quit (Shift+Delete, in the
  danger hue), a divider, Pause or Continue, Priority (a submenu: Low, Normal, High),
  a divider, Show in Files, Copy details (Ctrl+C), a divider, Details (Enter).
- The warning before ending something the desktop needs: the scrim over the window under its bar,
  a card 440 wide 134 under the bar (padding 26, radius 21, the raised token, a ring
  white 14%): the chip glyph 29 on a tile 44 (radius 10, white 8%), the title 21/600
  16 below, the text 13 (line 1.5, secondary, margin 8 0 21), Cancel (white 8%, the
  focus ring) and the danger button (gap 10, 34 high, 13/600). Cancel has the focus
  (its ring shows once the keyboard is used, as everywhere in sash-ui).
- Search: "3 of 398 processes match. The totals above are for the whole system."
  (13, tertiary, padding 13 21). No match: the magnifier 26 on a tile, "Nothing is
  running under that name" 21/600 (21 below), the text 13 (line 1.5, secondary, at
  most 400 wide, 8 below) and Clear the search (34, white 8%, radius 8, 13/600,
  padding 0 16, 21 below), centred.

CALCULATOR (owner, 2026-12-15, from the mockup 32 "Calculator (basic, scientific,
history, convert)"; logical px at 1x)

- The window (design 1, owner, 2026-12-25): Basic 377 x 497, Scientific 610 x 497 (its grid
  220 and a gap 13 more), the History pane 233 more; radius 13; glass as Software. A floating window takes its mode's width when the mode
  or the pane changes (PROPOSAL); a tiled, snapped or maximized one keeps its size and
  the keypad's columns flex (Flex 220 : 335).
- Type: DM Sans throughout.
- In the window's bar ("WINDOW BAR"): the mode in the middle, always one button with its
  chevron, its menu 4 under the bar; History at the right (glyph 17, white 12% while the pane
  is open; not in Convert). With the pane beside it the bar's things end where the pane
  starts, and the pane goes up to the window's top.
- The display: the space left, padding 21, right aligned: the sum 17/400 (line 21) at
  the secondary token, after "=" ending " ="; the result 55/400 (line 64) 8 below,
  shrinking to 44, 34, 28 and 21 while it does not fit (PROPOSAL); a sum or result too
  long even then shows its end after "…". An error says why in 26/500 ("Can't divide
  by zero"). Scientific: the angle chip in the result's line on the left: 28 high,
  radius 7, white 8%, padding 0 10, "Deg" or "Rad" 13/600.
- The keypad: padding 0 21 21, the grids 13 apart; keys 55 high, radius 13, 8 apart,
  four columns (335). Digits and the point: white 8%, 21/500. AC (C while there is an
  entry or an error), ( ), % and the operators: white 12% (the mockup's 13%), 17/600;
  the operator glyphs 23 at stroke 1.9. Backspace: white 8%, its glyph 23 at stroke
  1.7. "=": the accent with the on-accent token. Basic: AC ( ) % ÷ / 7 8 9 × / 4 5 6 −
  / 1 2 3 + / 0 . ⌫ =.
- Scientific: three columns (220) before it: white 5%, 17/500 at the text token (the
  mockup's 86%; PROPOSAL): 2nd, π (glyph 21), e / sin, cos, tan / ln, log, √ (glyph 21)
  / x², xʸ, 1/x / |x|, x!, EE. 2nd on (white 12%, a ring white 14%): sin⁻¹, cos⁻¹,
  tan⁻¹, eˣ, 10ˣ, ³√, x³. Raised parts (ʸ, ˣ, ⁻¹, which DM Sans does not have) are
  drawn as 11/500 labels (PROPOSAL); in the sum the inverse functions read asin, acos,
  atan, "⁻¹" reads "^−1" and the cube root "³√".
- The History pane: 233 wide, a line white 8% on its left, the History pane black 16%
  over the glass (light (PROPOSAL): the History pane black 4%). A head 55 (padding 0 13
  0 21): "History" 13/600 and Clear (34 high, radius 8, padding 0 8, 13/500 at the
  secondary token). The list (padding 0 13), newest first, grouped Today, Yesterday,
  Earlier (the shared section heading, 34 high, since 2026-12-26; before, 13/600 at the
  tertiary token, padding 8 8 2); entries
  padding 8, radius 8, right aligned: the sum 13 at the secondary token and the result
  17/600 2 below; groups 13 apart. "No sums yet" (13, tertiary) when empty. A window
  narrower than its mode and the pane together (a tile) shows the pane alone under the
  bar, full width (PROPOSAL); Page Up and Page Down move the list by five entries
  (PROPOSAL).
- Convert: padding 13 21 21. The kind picker: 34 high, radius 8, white 8%, padding 0 8
  0 12, gap 5, 13/500, the chevron 15; at the right "Rates from Fri 6 Nov" (13, the
  tertiary token). 13 below, two rows 55 high (radius 13, white 8%, 8 apart, padding
  0 16 0 13): the unit's code 13/600 with a chevron 13 (stroke 2.2) 3 after it, its
  name 13 at the secondary token beneath; the value right aligned 21/500. The unit
  picker and the value are each a control 43 high (the row less 12; the picker padded
  4 on each side, radius 8), the value cut to the row's room less 80 for the picker,
  at least 40 (PROPOSAL). With no rates the currency code shows "—" and both pickers
  are disabled; the note reads "Getting rates…" or "Offline: no rates yet" (PROPOSAL).
  Convert opens on Currency (EUR to DKK) once rates are there, unless another kind was
  chosen (PROPOSAL: the pair). The row
  typed into has a ring of the accent, 2 wide. Then the keypad, four by four: 7 8 9 ⌫
  / 4 5 6 AC / 1 2 3 swap (glyph 21) / ± 0 . copy (glyph 21); ⌫, AC, swap and copy
  white 12%.
- Menus: 196 wide, padding 5, radius 13, the raised token (as every menu): rows 34
  high (radius 8, gap 8, padding 0 10 0 8, 13/500): a check column 15 (the check 15 at
  stroke 2.1) and the shortcut at the tertiary token ("Ctrl 1", "Ctrl 2", "Ctrl 3").
  The kind menu lists Currency only while `calculator.online` is on; a unit menu shows
  the code 13/600 and the name at the secondary token; the currencies (31) in a grid
  of four columns of codes, cells 34 high, 2 apart (PROPOSAL).
- Glyphs: the mockup's own shapes (divide, times, minus, plus, equals, backspace, pi,
  square root, history, swap, copy, the chevrons, the check), drawn as masks in the
  text levels.
- Numbers: at most 10 significant digits with no binary noise, thousands separated by
  commas, the minus sign "−"; very large or small numbers as 1.5E20. Money to the cent
  (PROPOSAL).

CALENDAR (owner, 2026-12-22, from the designs 66 "Calendar" and 67 "Calendar, adding and
changing"; logical px at 1x; step 1: calendars on this computer)

- The window: opens at 1500 x 978, at least 420 x 300 (PROPOSAL), radius 13, glass as
  Software. Its things are in the window's bar ("WINDOW BAR"; owner, 2026-12-25, superseding
  the 55 row under it). Type: DM Sans throughout.
- Calendar colours, the same in both appearances: Teal #5EC4BE, Blue #6EA8FE, Violet
  #A78BFA, Rose #F2879B, Orange #F0965A, Amber #E8B04B, Green #7BD389, Grey #AEB6BE. The
  design has eight swatches; Orange and Grey are a PROPOSAL. Text and ticks on a full
  colour: #15191C.
- An event's box: its colour at 42% on the page, once it is over 22%; the name in white
  tinted 30% with the colour, the time and place white 80%. Light (PROPOSAL): 30% and
  15%, the name #12161A tinted 30%, the rest #12161A at 80%, a calendar's line or name on
  the page #12161A tinted 45%. The event chosen: the full colour.
- The bar: "WINDOW BAR". The sidebar is shown and hidden from the menu there and with
  Ctrl+B (superseding the toggle of "COLLAPSIBLE SIDEBARS" here).
- The sidebar: 233, collapsing as "COLLAPSIBLE SIDEBARS"; the narrowest page beside it 528
  (PROPOSAL). The small month: cells 29, today on an accent circle, the days shown on a
  band white 8%. The calendars: a 17 tick box in the calendar's colour and the name;
  "…" opens Your calendars (PROPOSAL); Add a calendar at the bottom.
- The heading: 76 high, the month 34/600 and the rest 34/400 at the secondary token;
  21/600 in a low window; back, Today and on at the right, 34 high.
- Day and Week: the hours column 72 (60 in a narrow window); the day names 42 high, today
  on an accent circle; all-day events as bars 25 high, radius 6, in the full colour, at
  most 3 rows; an hour 62 high, in Day 80. An event is 2 in, 8 narrower than its column
  and 3 lower than its time, at least 15 high; radius 8, padding 6 10. Under 40 high one
  line, under 66 the name and the time, from 66 the place too; under 90 wide the name
  only. Two at once share the column 60 to 40, 4 apart; more share it equally.
- Now: a line in #F2879B, 1 px at 35% across the week and 2 px over today, the time in a
  chip 20 high, radius 5, text #2A0A12. Light (PROPOSAL): #C22A4E with white text.
- A page narrower than the seven days need shows three (PROPOSAL).
- Moving an event: 15-minute steps; it follows in its full colour, a dashed outline
  stays where it was, and its time is in a white chip (light: #15191C with white text).
- Month: weeks of equal height; a cell's padding 6, its number 27, its lines 22 high and
  2 apart, then "3 more", which opens the day's whole list (280 wide). Year: four columns
  of months 250 x 233, cells 34 x 25; a dot shade says how full a day is.
- Schedule (PROPOSAL, in the search's look): days with something on them, a head each,
  rows of 34. Search: rows 60: the day 140, the time 150, the name, the place 210, the
  calendar 90; the part of the name found is marked.
- Your calendars: at most 820 wide, rows 66: a swatch 34, the name and its line, how many
  events, a menu button. Its editor: the name, eight swatches of 33, "New events go
  here", and Remove (the danger token on it at 16%; light (PROPOSAL): #B4233F at 10%). In the
  dark theme that text is about 4.4:1 on its fill, just under 4.5 (for the owner).
- Calendars by link (step 2). From design 67: groups with a heading, how they stand
  ("Up to date, 4 minutes ago") and Sync now at the right; "Follows a link, read only";
  Danish holidays under On this computer in #6EA8FE. PROPOSAL, as the design shows no
  page for them: the group's name By link, first, in the sidebar 5 above the next group
  and on Your calendars 21; the holidays' line "Worked out here, read only" and "10 a
  year"; what is wrong with a link in its line ("No connection. Synced 2 hours ago").
- Add a calendar (PROPOSAL): a card 343 wide, padding 21 8 8, with three rows 55 high,
  padding 0 13, radius 8, a glyph 17 and two lines: On this computer, By link, Danish
  holidays. A link's card is a calendar's editor with the address first, 8 under it what
  it is or, in the danger token, why it is refused; in place of "New events go here" how
  it stands.
- The details of an event only read (PROPOSAL): under the calendar a row with a globe
  (the holidays: a flag) and where it comes from; Close in place of Edit and Delete.
- Popovers: the popover surface, radius 21, padding 21, 8 from what opened them. The
  details 343 wide; in Day a pane of 400 at the right instead. New event 386: the line
  21/500, the words understood on the accent at 28%; the day and times as small buttons;
  the place; the calendar; More options. The whole form 440 (PROPOSAL): labels 89 wide.
  The repeat editor 440, padding 26, day buttons 42 x 34. The day picker's cells 29. The
  menu 233, radius 13; lists at most 300 high, rows 34. No shadow (a known difference).
- Undo: a note at the bottom centre for 8 s (PROPOSAL).
- First start: the icon at 89, a title, two lines and two buttons.

DESKTOP (owner, 2026-12-15; docs/desktop-investigation.md; logical px at 1x)

The desktop folder's items on the wallpaper's own surface (the background layer), no
surface of their own. No mockup: every value below not taken from another section is
a PROPOSAL.
- The grid: fixed cells 89 x 110 (PROPOSAL: the Fibonacci scale), 8 apart (the inner
  gap), from the top-left of the usable area: the dock's zone (13 + 81) taken off the
  dock's edge, then the outer gap 13 on every side. Filled top to bottom, then left to
  right; as many whole cells as fit.
- A cell: radius 13 (Files' cells), padding 8 5 5 (PROPOSAL); the icon 55 (PROPOSAL;
  an app shortcut's app icon, a picture's thumbnail fitted to 55 x 40 at radius 4,
  else the type icon as Files draws it); 5 below it (PROPOSAL) the name, 13/500 in the
  text token, centred, at most two lines of 17 (PROPOSAL), cut with an ellipsis. An app
  shortcut shows the app's name.
- Hover: the overlay 5%; pressed 8% (sash-ui's states). Selected, and a folder that a
  drop would go into: white 12% (Files' drop-target style; light: the light overlay
  12%). The keyboard's item: the focus ring (2 px accent, 3 off).
- The selection box (drawn on empty desktop): the snap preview's style, the accent at
  12% with a 1 px accent edge at 60%, square corners (PROPOSAL).
- The flashlight while something is dragged over the desktop: each cell within 2.5
  cells (PROPOSAL) of the cell under the pointer is a squircle (the superellipse with
  n = 4) filling the cell in the overlay 12%, at alpha 1 - distance / 2.5 (distance in
  cells between the centres: full at the pointer's cell, gone 2.5 cells away). The cell
  the held item would land in: the accent at 12% (the snap preview's fill). Over a
  folder there is no landing cell; the folder shows selected.
- Motion: pointer motion is never animated. At a drop on the desktop the items glide
  from where they were let go into their cells: 233 ms, the design's curve (things
  that travel); with Animations off they jump.
- The drag picture: Files' (the icon, here 55, and for two or more the count on an
  accent badge 19 high, radius 10, padding 0 5, 13/600 in the text-on-accent token, its
  top right corner 8 outside the icon).
- The menus: the shared menu style (an overlay surface with the keyboard, closed by a
  press outside). An item: Open, Open with (the apps that take the type, at most 5,
  by name under a header), Rename, Move to Trash, Copy, Cut, Show in Files. The empty
  desktop: New folder, Paste, then Arrange, Open desktop folder, then
  Wallpaper… (Settings).
- Rename: in place, the cell's name replaced by sash-ui's small text field.
- Changes to the folder within 144 ms (PROPOSAL) are read as one.

SCREENSHOTS (owner, 2026-12-16; docs/capture-x11-investigation.md; logical px at 1x)

No mockup: every value below not taken from another section is a PROPOSAL.
- Keys (superseded, owner 2026-12-19, "SCREENSHOT TOOL (mockup 56)"): Print opens the
  screenshot tool, Shift+Print the whole screen at once, Alt+Print the focused window
  (its visible rectangle with its bar and rounded corners; outside the corners is
  transparent). Nothing is shown while sash-wm takes the picture (no flash, no sound).
- The region selector (now only an app's interactive screenshot, the Screenshot
  portal; the keys use the screenshot tool): a full-screen overlay surface with the keyboard showing the
  frozen picture; outside the selection the scrim token (black 55%, as the polkit
  prompt's); the selection's edge 2 px of the accent just outside it (the focus ring's
  width); inside it the picture as it is. Square corners (PROPOSAL: a picture is cut
  square).
- The hint: a chrome-surface pill at the top centre, 21 from the top edge (PROPOSAL),
  34 high, radius 17, padding 0 13, the small text style in the text token: "Drag a
  region, or use the arrows (Shift+arrows resize). Enter takes it, Escape cancels".
- The keyboard: the first arrow shows a centred rectangle half the screen's size
  (PROPOSAL); the arrows move it 34 (the keyboard move step), Shift with the arrows
  resizes it from its bottom right corner (never under 34); Enter takes it (the whole
  screen when nothing is chosen), Escape cancels. Letting go of a drag takes it; a
  drag under 3 px on both axes is a click and takes nothing (PROPOSAL).
- Saved as "Screenshot YYYY-MM-DD HH-MM-SS.png" (mockup 56; the local time; " (2)" up to " (99)" when
  the name exists) in the pictures folder's Screenshots folder, created with mode 0700;
  the file 0600. No motion.
- The notification (superseded for the keys by the tool's card, mockup 56; kept when
  nothing could be made or saved): the shared banner, app name "Screenshots", the picture fitted in
  89 x 89 as its image; "Screenshot saved" / "In Pictures, Screenshots, and copied to
  the clipboard" with Open (Gallery, else the default app for PNG pictures). When it
  could not be saved: "Screenshot copied" / "It could not be saved in Pictures,
  Screenshots".
- The consent dialog (the Access portal, every "Allow …?" an app's portal asks): the
  polkit prompt's overlay and card ("Authentication prompt": 377 wide, padding 21,
  radius 21, 13 apart, the scrim), the portal's title in the title style (at most two
  lines), its subtitle in the label style (at most three, PROPOSAL), its body in the
  small style, secondary (at most four, PROPOSAL); Deny and Allow (the accent) at the
  right, 8 apart, the portal's own labels when it gives them. The keyboard starts on
  Deny (Enter alone never allows); Left and Right move between the two; Escape is
  Deny. The surface going away (or the session locking) answers nothing: the portal
  remembers nothing and asks again next time.
- An app's interactive screenshot (the Screenshot portal) is the same region selector;
  Enter gives the whole screen, Escape gives nothing. An app allowed "at any time"
  gets the whole screen with nothing shown.

SCREENSHOT TOOL (mockup 56) (owner, 2026-12-19; the owner's mockup 56 "Screenshot tool
close-up with dimensions"; logical px at 1x)

From the mockup unless marked PROPOSAL. Fonts DM Sans (as the mockup).
- Opens: Print (sash-wm freezes the screen and sends the picture with the windows drawn
  on it, sash_shell_v1 version 21); in the mode used last, with the last area drawn
  (kept for the session only: no setting). Shift+Print the whole screen at once,
  Alt+Print the window in use at once. Nothing opens or stays while locked.
- One full-screen overlay surface with the keyboard shows the frozen picture; the bar,
  ring, dark and handles are never in the picture.
- The bar: the shell's glass (the glass tint, the 8% edge, the 10% highlight; real blur
  behind it while glass is on), 50 high (8 + 34 + 8), padding 8, its parts 8 apart,
  radius 21, centred 8 above a bottom dock, 13 above the screen edge with a side dock
  (or an auto-hidden one); it moves to the top, 21 from the top edge (PROPOSAL: the
  toasts' 21), when the area reaches under it.
- Close: 34 square, radius 13, the close glyph 17 at a 1.7 stroke (white 85% on dark
  glass; light: the text token, PROPOSAL).
- What to capture: a track at the overlay's 8% (white 8% dark), radius 10, padding 3,
  its parts 2 apart; a part 28 high, radius 7, 10 either side, the glyph 15 at a 1.8
  stroke, 6 to its name. The chosen part: the accent with the text on the accent
  (#0B1F1E dark, #FFFFFF light), 13 / 600; the others 13 / 500 in the glassed secondary
  (white 72%). Glyphs (the mockup's own, on its 24 grid): four rounded corners (Area),
  a window with its bar (Window), a screen on its stand (Screen).
- Options: 34 high, 10 either side, 13 / 500 in the text token, a chevron 13 at a 2
  stroke 6 after it; radius 13; the overlay's 12% while its menu is open.
- Capture: the accent, radius 13, 13 either side, 13 / 600 on the accent; "Capture", or
  "Capture in 3 s" / "Capture in 10 s" with a delay.
- The Options menu: the power menu's style, 233 wide, padding 5, radius 13, the popover
  token with the hairline, 8 above the bar centred on its button; a header "Delay" 21
  high in the dock menu's label colour; rows 34 high, radius 8, 10 either side, a tick
  slot 17 (tick glyph at a 1.7 stroke), 10 to the label; lines 1 px, 5 above and below,
  8 in from the sides. Rows: None, 3 seconds, 10 seconds; Show the pointer (shown
  disabled: pictures never have the cursor; an owner question); Copy to the clipboard
  (on by default); Save to with "Screenshots" in the label colour and a chevron right
  13 at a 2 stroke 3 after it (PROPOSAL) (shown disabled: no
  folder chooser yet; an owner question). A choice closes the menu.
- What is taken: a ring of 2 px of the accent just outside it; the dark black at 45%
  over everything else (sash-theme SHOT_DARK, both appearances). On a window the ring
  follows radius 13 (the window radius) and the dark covers the corners outside it. The
  whole screen: the ring along the screen's edges, no dark. Nothing drawn yet: the whole
  picture dark.
- The area: eight handles 13 round, handles white with a 1 px line of black 35%
  (sash-theme KNOB and SHOT_HANDLE_EDGE), 34 to grab; the size "W × H" in picture
  pixels under it: 21 high, radius 6, 8 either side (PROPOSAL), 13 / 500 white on the
  dock menu's chip (#15191C at 86%) with its 14% edge, 10 under the ring (inside the
  area's bottom when there is no room, PROPOSAL).
- Pointer: Area: drag to draw (a drag under 3 px on both axes draws nothing,
  PROPOSAL), drag inside to move, handles resize (past the other edge it turns over).
  Window: the window under the pointer gets the ring; a click takes it. Screen: a click
  takes it. A press outside the open menu only closes the menu.
- Keys: A, W, S choose the mode; Enter or Space capture (or press the control the
  keyboard focused); the arrows move the area 1 px, with Shift 10 px; Ctrl with the
  arrows resizes it from its bottom right corner (PROPOSAL); the first arrow with no
  area draws a centred one half the screen's size (PROPOSAL); in Window mode the arrows
  step through the windows, topmost first (PROPOSAL); Tab and Shift+Tab walk Close, the
  three parts, Options and Capture; Up and Down walk the open menu; Escape closes the
  menu, then the tool. P (show the pointer) is not built.
- Countdown: the tool closes (the dark lifts, the screen works as usual) and the bar
  shrinks to the count in its place, on the overlay layer, taking the keyboard only
  when clicked: the glass bar (50 high, padding 8, radius 21), a 34 round accent count
  17 / 600 on the accent, 10 to "Capturing in N seconds" 13 / 500 in the text token
  (3 after it), 10 to Cancel (34 high, 13 either side, radius 13, the overlay's 8%).
  Cancel, or Escape while it has the keyboard, stops it; locking stops it.
- The card after the shot (replacing the banner): the toasts' place, 21 from the top
  and the right, on the top layer; 377 wide, padding 13, radius 21, the glass; the
  picture 89 high and 55 to 144 wide to suit the shot (the middle of it, as cover),
  radius 8, on the dock menu's 6% backdrop with its 14% edge, 13 to the text: "Screenshot
  saved" 13 / 600, "Copied to the clipboard" in the glassed secondary (only when
  copied), "Pictures / Screenshots" in the secondary token, lines 18 high (13 at 1.35);
  13 under it the buttons, 34 high, radius 8, the overlay's 8%, 8 apart: Open and Show
  in Files share the width, Delete 34 square with the trash glyph 17 at a 1.7 stroke.
  It stays 5 s, longer under the pointer (5 s more from when it leaves). Open: Gallery,
  else the default app for PNG pictures. Show in Files: its folder with the file chosen
  (the folder's default app, as Show in folder). Delete: to the Trash (PROPOSAL, the
  mockup says removes), the card then says "Moved to the Trash" with Undo, which brings
  it back. Not saved but copied: "Screenshot copied" / "It could not be saved", no
  buttons. No slide-in (PROPOSAL: no motion yet).
- The file: "Screenshot YYYY-MM-DD HH-MM-SS.png" in Pictures / Screenshots (0600), the
  same picture on the clipboard (when the option is on).

SCREEN SHARING (owner, 2026-12-17; docs/capture-x11-investigation.md, section 3; logical
px at 1x)

No mockup: every value below not taken from another section is a PROPOSAL.
- The picker (every time an app asks through the ScreenCast portal): the consent
  dialog's overlay and card (377 wide, padding 21, radius 21, 13 apart, the scrim).
  "Share your screen?" in the title style; "Asked by «app id»" in the label style,
  secondary ("An app wants to see what you choose." when the app has no id); then the
  choices, one full-width button each (PROPOSAL): "Entire screen" when the app takes
  monitors, then each window by title (its app's name, else its app id, when untitled),
  most recently focused first, at most the dock menu's count. The chosen one is the
  accent fill with its checked state (the polkit prompt's "Whose password" rows); the
  screen is chosen first, else the first window. Cancel and Share (the accent; disabled
  with nothing chosen) at the right, 8 apart. With nothing to offer: "There is nothing
  to share" in the label style, secondary.
- Its keyboard: it starts on Cancel (Enter alone never shares); Tab and Shift+Tab move;
  Enter or Space on a choice chooses it; Escape cancels. The surface going away or the
  session locking answers Cancel. No preview, no "Include the pointer" (PROPOSAL: the
  pointer is never in the stream).
- The indicator: while sash-wm serves any capture session, the dock's sharing button and
  its menu ("DOCK"). It follows sash-wm's own count; no animation. While sharing the dock
  stays shown, also with `dock.autohide` on (owner, 2026-12-17), except over a fullscreen
  window.

DOCK (design 76 "The dock, redesigned", owner, 2026-12-23; logical px at 1x; PROPOSAL where
marked). It replaces the dock of the mockups 09 and 10, the workspace capsule (W2) and the
app menu of mockup 52. Its glass, corners, padding, rows and lines are "SHARED PANEL AND
MENU LOOK".

The bar
- The icon plus 26: 81 high with icons of 55, radius 26, 13 from the screen's edge; its
  zone 94. `dock.icon_size` 34, 44, 55, 72, 89: 60, 70, 81, 98, 115. Padding 13 before the
  first icon and 8 after the clock; the icons 8 apart. Only the apps change size.
- The apps button: four rounded squares 40 across at every icon size, three outlined
  (stroke 1.9), the fourth filled at 45%.
- Too many things for the screen: the icons get smaller, one of the five sizes at a time,
  down to 34, before anything is left out.
- Pointed at: a square of 8% behind the icon, 4 bigger on each side, its corners the icon's
  plus 4; with its menu, its windows or a file over it the same at 12%. 6 bigger and
  corners 8 behind a tray icon. The clock and the status button light up as 55 high buttons.
- Marks under an app, 3 high, 5 below the icon, 3 apart, one per window, three at most:
  21 wide in the accent for the window in front (also under the apps button while the
  launcher is open), 5 wide at white 62% for another window in sight, 5 wide at 30% for one
  out of sight (minimized or on another workspace). On a side dock they are beside the icon
  on the outer edge, 5 from it. Minimized windows have no tiles of their own.
- A count on an app's icon: messages, mail and calls waiting in the notification list
  (categories im, email and call); an accent pill at the icon's upper right corner; no
  bouncing.
- Lines between the groups, white 20%: 1 x 34 after the apps, 1 x 21 between the others.
- Workspaces, once there is more than one: their numbers in the "SEGMENTED CONTROL" (owner,
  2027-01-01; before, squares of 21 without its box), upright on a side dock; the one shown is
  the chosen one. One whose menu is open is on 12% too. `dock.workspaces` off hides them.
- The tray: icons 21, 13 apart, no capsule. The arrow: "TRAY POPUP".
- The sharing button: 34 square, radius 8, the danger colour at 16%, the desktop glyph 21.
- The clock: 84 x 55, radius 13: the time 17/500, the date 13/400 quiet; on a side dock 55
  x 55, the hour over the minute.
- `dock.autohide` (PROPOSAL, 2026-12-16): see above, unchanged.

What happens
- A click on an app: not open, it opens; open, it comes to the front; in front, it is
  minimized; with several windows they are shown (the window cards) to choose from. A
  middle click or Shift+click: a new window. The same thing clicked again closes its menu.
- The pointer resting 400 ms: an open app shows its windows, anything else its name (the
  tray's label). From one to the next at once; gone 233 ms after the pointer left
  (PROPOSAL), unless it went to the cards.
- The wheel on an app goes through its windows in the order they opened; on network and
  sound it changes the volume.
- Files dragged onto an app open in it when they are let go; held there for 500 ms its
  newest window comes up and the drag goes on. An app that opens no files refuses them. An
  app that takes one file is started once a file, at most 8 times (PROPOSAL).
- The keyboard: Super+T. It starts at the app in front, else the apps button; the arrows
  move and go round, Home and End, Enter opens, the Menu key opens the menu; Escape or
  Super+T again gives the keyboard back. A hidden dock slides in meanwhile. An open panel,
  menu or launcher closes for it; a question (a password, a consent, logging out, the
  screenshot tool) does not, and Super+T does nothing there or while locked.

The window cards (resting on an app, and the click on one with several windows)
- Padding 5, radius 15, 8 from the dock. A card 177 wide, radius 10: the picture 167 x 104,
  radius 8, 5 in; 8 below it the title 13/500 on one line, 3 further in. At most four, the
  newest first, side by side, then "Show all N windows" (PROPOSAL); one above the other on
  a side dock (PROPOSAL). The close chip 21, radius 6, 5 from the picture's upper right
  corner.

The menus (a right click, or the Menu key), in this order: what the thing can do, its
windows, what the dock can do, then closing. Red only for Force quit and Stop sharing.
- An app: New window (Open when it is closed; none for Settings; an action named
  "new-window" takes its place; "Ctrl+N" beside it for the Text Editor only, whose key is
  known), its own actions (at most 8); from two windows "Windows" and a row each (65 high:
  the picture 89 x 55, radius 5, 5 in; the title and under it In front, Minimized or
  Workspace N), at most four, then "Show all N windows"; Keep in dock (an accent check while
  it is), Add to desktop (closed apps), Move to; Close window or Close all windows, Force
  quit.
- Move to, a submenu of 165 beside its row, 7 over the menu's edge, never lower than the
  menu (PROPOSAL): Workspace N and New workspace, Display N, Left and Right in the dock (Up
  and Down on a side dock). It moves every window of the app (PROPOSAL). Submenus open by a
  click, Enter or Right and close by Left, Escape or the row again (PROPOSAL).
- Files: "Places" with Home, Documents, Downloads, Pictures (those there are) and Trash
  with how many things are in it.
- An app that is playing: its icon 34, the title 13/600 and the artist 13/400, then
  Previous 34, Play or Pause 44 in the accent and Next 34, 13 apart; Show window instead of
  New window.
- The apps button: Files, Terminal (the user's terminal: the pinned, else the last used,
  else any app of that category; PROPOSAL), System monitor, Settings; Show desktop Super+D;
  Lock Super+L, Power (Sleep, Restart, Shut down, Log out). Restart, Shut down and Log
  out count down ("LEAVING: THE COUNTDOWN"; owner, 2027-01-02). Force quit still asks once
  more in its row ("Quit and lose changes?"; a second press at least 377 ms later).
- Between things, the dock's own, 291 wide, rows 44: Position (a side another display
  touches is grey), Icon size (a slider of 148 with the five sizes; it takes effect when it
  is let go, PROPOSAL), Hide by itself, Show workspaces; Dock settings. It stays open while
  they are used. The design leaves the slider to the browser; on light glass it has a 1 px
  line of #454D54 just outside its white knob (the quiet text's colour, PROPOSAL).
- A workspace: "Workspace N" and its windows with the app's name (four with pictures, eight
  more by name, PROPOSAL), Bring all windows here (grey on the one shown), Close all
  windows.
- The sharing button: "Sharing your screen", a row per app with Stop, then Stop sharing.
- Network and sound: "Play sound on" and the outputs (at most 8), a check on the one used;
  Mute microphone; Network, Sound and Power settings.
- The clock: Do not disturb; Copy date and time, Open Calendar; Date and time settings.
- A menu that lists something still being read opens when it has come, or without it after
  233 ms (PROPOSAL).
- Opening: a menu, the cards and the panels fade in and move 8 away from the dock in 120
  ms; at once with Animations off. Escape, a press outside or the same thing again closes
  them.
- Keys in a menu: Up and Down, Enter; Delete closes the window on the row.

Colours not in the shared look (a test reads these lines):
- dark: labels white 72%, preview backdrop white 6%, preview edge white 14%, close chip
  #15191C at 86%.
- PROPOSAL, light: labels #1B2126 at 72%, preview backdrop #1B2126 at 6%, preview edge
  #1B2126 at 14%, close chip white 86%.

APPS AT SMALL WINDOW SIZES (owner, 2026-12-19; logical px at 1x; all PROPOSAL)
- Scrolling (PROPOSAL, 2026-12-23): a wheel notch goes 55 at the normal scroll speed, in
  every Sash app; a touchpad goes its own distance. A list that moves by whole rows (the
  launcher, long menus, quick settings' lists, the Calculator's history, the Text
  Editor's sidebar and tabs) goes one row a notch. Both follow the scroll speed setting;
  the volume and brightness indicator stays at one step a notch at most.
- Smooth scrolling (owner, 2026-12-26; the values PROPOSAL): in Sash's own apps a notch,
  a page key and a widget brought into view by the keyboard glide there, 144 ms on the
  one curve ("Motion"). Notches in a row add up: each brings its own 144 ms glide, so a
  spin moves faster and is at rest 144 ms after its last notch. A jump further than 1.5
  times the view's height glides only its last 1.5 heights. Turning the other way starts
  from what is drawn. Fingers, fine wheels and a dragged scroll bar are followed at once,
  with no glide. What is drawn is always on whole physical pixels. A press stops a glide
  where it is drawn. Off with "Smooth scrolling" or "Animations" off.
- Files and its dialog (owner, 2026-12-26; PROPOSAL) go 55 a notch like a page, whatever
  their rows' heights, and may rest with a row cut at both edges. Rows are cut at the bar (design 87): the 13 above the first row
  scrolls away with it.
- Other lists of rows show the row cut at their lower edge at rest, and at both while they
  glide.
- Scroll bar of a scroll container: the long menu's bar (3 wide, the faint text tone,
  radius 1.5), inset 5 from the right, top and bottom (the inset is PROPOSAL); shown
  only while the content overflows.
- A list or folder area keeps at least 233 wide (System monitor, Files): a side pane
  hides before it goes under.
- Process names keep at least 144 (System monitor): figure columns drop from the right.
- Software's Discover banner shows its picture only on a page at least
  34 + 270 + 34 + 144 + 118 wide (270 for its text and buttons).

COLLAPSIBLE SIDEBARS (owner, 2026-12-19; docs/plan.md "Collapsible sidebars"; logical px
at 1x; all PROPOSAL)
- The toggle: 34 x 34, radius 8, the sidebar glyph (Tabler layout-sidebar) at the app's
  toolbar glyph size (17; Settings 15), the overlay at 12% while the sidebar shows and 8%
  while hidden (Files and Gallery: their on-style, the 12% fill with the focused outline);
  first in the toolbar (Settings: at 13, 13 from the corner under the bar, 34 + 8 left of
  the search field while docked, a 47 px band above the page card while hidden; Text
  Editor: where it was). Shortcut Ctrl+B. Settings' page column keeps an 8 px margin on
  its left while the sidebar is not docked.
  In Calendar, Gallery, Software and System monitor (owner, 2026-12-25) it is one of the window bar's
  glyph buttons, only while the sidebar is not beside the page; Hide sidebar is in the menu.
- Files (design 87, "FILES") docks its places from 720 wide and has the menu button only while
  they are hidden.
- The narrowest page beside the docked sidebar: 377 (Software, the file dialog,
  Gallery, System monitor, Text Editor: collapses under 233 + 1 + 377 = 611); Settings
  472 (collapses under 705).
- The sidebar over the page: its own width (233) and a 1 px hairline on its right edge,
  the popover surface, full height under the toolbar, no scrim.
- Minimum window sizes: Settings 480 x 334 (with its bar), Software 425 x 300, Files 506 x 340, the
  file dialog 548 x 340, Gallery 440 x 300, System monitor 564 x 300, Text Editor
  420 x 300, Calculator 300 x 300 (opens at 377 x 497), Calendar 420 x 300. Each is the toolbar's fixed
  controls with a search or path field of 144 (the menus' minimum width), except
  Settings (every row keeps a readable label), Text Editor (the find bar) and
  Calculator (the keypad's four columns).
- Files' list beside the details pane keeps names at least 144 wide (else the pane
  waits). Gallery's viewer stage keeps at least 415 (21 + 150 + 13 + 55 + 13 + 150 + 13):
  the details pane is left out under 716. The file dialog's Save footer goes to two rows
  under 700. The Text Editor's find and replace fields narrow to 89 at the least (the
  rest of the find row with its padding: 300).

CLOCK PANEL AND NOTIFICATIONS (81) (owner, 2026-12-23, "Clock panel and notifications,
redesigned, with dimensions"; logical px at 1x; sash-shell/src/popover/clock_panel.rs and
sash-shell/src/notifications/banner.rs)

It replaces the calendar popover, "NOTIFICATIONS (mockup 58)" but for a pop-up's edge, and
the B4 and B4b PROPOSALS (PANELS) where they differ. Font DM Sans. The design draws the
panel in both appearances and pop-ups in dark only: every light value of a pop-up's own is a
PROPOSAL.

- Colours in one line (the tests read it; a toast's edge and shadows are "THE EDGE OF THE
  GLASS", these are its edge with the glass effect off, as it was, and what is its own):
  dark, glass off: soft shadow black 25%, contact shadow black 20%, outer line black 8%,
  inner line white 8%, top highlight white 10%, picture ring white 10%, pile #15191C at 56%,
  menu line white 10%, menu shadows black 45% and black 25%; (the light values are a
  PROPOSAL) light, glass off: soft shadow black 14%, contact shadow black 10%, outer line
  black 8%, inner line white 38%, top highlight white 55%, picture ring black 10%, pile
  #ECF0F4 at 60%, menu line black 8%, menu shadows black 22% and black 12%.
  - The pile is the panel's tint at three quarters.

The clock panel: 377 wide, padding 13, radius 26, the panel's glass, fills, quiet text and
lines ("SHARED PANEL AND MENU LOOK"), 8 above the dock. 672 high with three notifications
and two events, 507 with no notifications. Lines are 1 px, 8 above and below.
- The heading, 34 high: "Notifications" or "No notifications" 17/600, 8 in; Do not disturb
  34 round with a moon of 17, the accent while on; 5; "Clear", quiet, 34 high, padding 0 10,
  radius 8. Clear leaves the important ones.
- A notification: a row at least 55 high, radius 13, padding 9 10 9 8, gap 10: the app's icon
  34 (a system notice's glyph 21), the title 13/600 with the time at the right, 8 apart, the
  body on one line, quiet. Pointed at, or with the keyboard: 8%, and the time is a close
  button 21 square, radius 6, 12%, glyph 13 at a stroke of 2. Something under way has a
  bar 5 high, 7 above and 3 below. A click opens it in its app.
  - Pulled sideways past 89 (PROPOSAL) it is cleared; short of that it glides back in 233 ms
    (PROPOSAL). Delete clears the one with the keyboard (PROPOSAL).
  - Several from one app are one row with "3 more from Telegram" until clicked. Opened: a line
    34 high (the app's icon 21, its name 13/600, "Show less"), then rows 47 high, padding 5
    10 5 8, their words in line with the others'.
  - Important first, then the newest. Three show; more scroll in their own part.
- The month: 34 high, its name 17/600, "Week 45" quiet, two arrows 34 square (17, stroke 2).
  The weekdays 25 high, quiet; always six rows of 31. A day is 13/500 in a circle of 28:
  today the accent, 600; the chosen one a line of 1.5 in the text token; another month's days
  at 62% of the quiet text; a day with events a dot of 4 in the accent under its number. The
  arrow keys walk the days, Page Up, Page Down and the wheel turn the months.
- The day: "Today" or its name, a heading 29 high, 13/600, quiet; two events, 44 high,
  padding 0 10 0 8: the time in 42 (or "All day"), 13, the name 13/600 over the place (else
  the first line of its notes), quiet. "Nothing planned" with none. Two clicks on a day
  within 400 ms (PROPOSAL) open Calendar on it.
- The footer, 34 high: "Open Calendar" (glyph 17, padding 0 13 0 10, gap 8) and the city at
  the right, quiet.
- A small screen: the events go first, then the third notification, then the second and the
  panel scrolls (PROPOSAL).

Pop-ups:
- The surface: each toast is its own top-layer surface, the card inside its shadow
  (55 to the left, 21 above, 76 below, 21 to the right, the right margin itself); only
  the card (and an open More menu) takes the pointer (an input region).

- The toast (every kind keeps this frame):
  - Shape: 377 wide, padding 13, radius 21, 13 between the icon and the text.
  - Glass: the panel's (#15191C at 74%; light #ECF0F4 at 80%), the chosen blur
    (Medium 55), saturation 135%.
  - The edge, painted back to front: the soft shadow, the contact shadow, the outer edge,
    the glass, the inner edge, the top highlight ("THE EDGE OF THE GLASS"). The shape is
    snapped to whole pixels first; the lines take no layout room.
- The icon: the app's, 34. A system notice (the shell's own) has a bare glyph of 24 (stroke
  1.7) in a box of 34; an important one's is the danger colour (#F2879B, light #B4233F).
  Urgency changes nothing else in the look.
- Text: 13 in lines of 18.
  - The title 13/600 in at most 2 lines (PROPOSAL), the time at its end, 8 apart, never
    wrapped. The body quiet, at most 3 lines; opened, at most 8 (PROPOSAL); cut with an
    ellipsis. A pile's count line ("3 more from Telegram").
  - The time and the count line: the design's white 62% dark, #4C555C light.
  - The app's name is not drawn; a screen reader reads it.
  - Times: "now" under a minute, "N min ago" under an hour, then the time of day.
- Buttons:
  - 8 under the text and 3 out to its left, 28 high, padding 0 10, radius 8, 5 apart, as
    wide as their word, 13/500; the first 12%, the others bare and quiet. A reply comes
    first.
  - More than three (not in the design, kept as it was): the third is "More" with a chevron
    13 at a 2 stroke, 5 after its label. It opens a menu 178 wide, 5 under the button: the
    popover token, radius 13, padding 5, the menu line inside, no outer line, the menu
    shadows (0 1 2 and 0 13 34); rows 34, radius 8, padding 0 10, 13/500, the row under the
    pointer 8%.
- Close and Show all: 21 square, radius 6, 12%, glyph 13 at a 2 stroke, on the title's line.
  - Close takes the time's place while the pointer is on the toast; an important one's is
    always there.
  - Show all (a chevron), 5 to its left, only when the text is cut (not in the design;
    owner, 2026-12-20). A click on the card elsewhere is the default action, as is Open.
- Reply: the field takes the buttons' place.
  - The field: 34 high, radius 8, 8%, an accent line of 2 inside, padding 0 10, 13/500.
  - 5 to Send: 34 round, the accent, an arrow up of 17 at a 2.2 stroke.
  - Enter sends and closes the toast; Esc brings the buttons back.
- A picture (image-data; image-path is refused): 55 square, radius 8, cover-fit, 13 from the
  text at the right; the 1 px picture ring outside it. The app icon stays.
- Something under way (`value` 0 to 100): the body, 8, a bar 5 high (radius 3, the accent
  over 12%), 5, the body's second line as the time is ("1.2 of 3.4 GB"), then the buttons
  (an action keyed `cancel` is Stop). No countdown while a value is given.
- The screenshot card: as "SCREENSHOT TOOL (mockup 56)".
- A new song: one row, centred, gap 13, 73 high: the cover 47 (radius 8, PROPOSAL, with the
  picture ring; the player's icon without one), the title 13/600 over the artist, quiet, then
  previous 17, play or pause 21 and next 17, each in 34, radius 8, bare. A player that cannot
  skip shows play or pause only.
- A pile (several from one app on the screen): one edge under the toast, 13 in from each
  side, 8 lower, 34 high, radius 17, the pile colour and the inner line; no blur or shadow
  of its own (one blur region per surface), drawn only where the card does not cover it. The
  slot is 8 taller.
- After Do not disturb: the moon, "6 came in while it was quiet", "Telegram, Discord and
  Thunderbird", and "Show them".
- The battery (from the design's example): at 5% an important "Battery at 5%", "Plug in soon.
  The computer sleeps at 2%."; at 2% the computer locks and sleeps, once a
  discharge: again only after it was above 5% or charging for 144 s (PROPOSAL). Never
  while plugged in; a shell that starts at 2% only warns.
- On the screen:
  - The main display's usable area, top right: 21 from the top and the right, 13
    between toasts, the newest on top, three at most (a pile counts once); a fourth
    sends the oldest to the list.
  - The top layer; a critical toast on the overlay layer while a full-screen window
    shows.
  - The others slide down when one comes: 233 ms on the design's curve (the Motion
    ramp; decided 2026-12-20).
  - Sounds (owner, 2026-12-24): one short sound for a toast that is on the screen, 100 ms
    after it is drawn (PROPOSAL), so several that come together make one. None for the Now
    playing toast or a player's own, for a change in place, or while locked.

ACCOUNT MENU (mockup 61) (owner, 2026-12-22; "Launcher: the menu on your name, with
dimensions")

- Your name in the launcher's footer is a button ("LAUNCHER"). The name is cut past 233
  (PROPOSAL).
- The menu is 233 wide (design 78), in the look of the menus over a panel, its left edge in
  line with the name's, 8 above it.
- First row 55 high: avatar 34, 10, the full name 13/600, "Account settings" in the menu's
  label colour. Rows 34 high as in the power menu, "Super+L" at the right of Lock. Lines as
  there. "Switch to" is a section label (21 high); a person's row has an avatar of 21 in the
  glyph's place and a note at the right: "logged in", or "log out first" on a disabled row.
  At most 8 people (PROPOSAL). Avatars without a picture: initials on the accent at 20%.
- The log out question: the scrim; a card 440 wide, padding 26, radius 21, the popover
  token, an edge of the menu's edge token; the title in the title style, 8, the line in
  secondary text, 21; shared rows (the picture 28, the app's name over its window's title;
  until 2026-12-26 a raised list of radius 13 with icons of 34), five at most, the last counting the rest (PROPOSAL); 26; Cancel and "Log out anyway" 34 high,
  radius 8, 10 apart, at the right, the second the danger colour on itself at 16%.
- Apps have 3 s to close before the question (PROPOSAL). The light values are PROPOSAL.

LEAVING: THE COUNTDOWN (owner, 2027-01-02; the looks are PROPOSAL, no board yet)

- Restart, Shut down and Log out, from the launcher's menus and the dock's, ask nothing: a
  countdown of 5 s covers the screen. It goes on at once, when the time is over, or not at
  all. Sleep and Lock act at once; the lock and login screens keep their own question.
- The active display's whole screen, above everything: the scrim (black 55%) over blur 55
  while the glass effect is on, the scrim alone when it is off. Other displays stay as they
  are.
- In the middle the log out question's card: 440 wide, padding 26, radius 21, the popover
  token, the menu's edge. "Shutting down in 5 seconds" in the title style ("Restarting in",
  "Logging out in"; "1 second"), 8, "Open windows close. Save your work first." in secondary
  text, 26, Cancel and "Shut down now" ("Restart now", "Log out now") in the danger colour on
  itself at 16%, 34 high, 10 apart, at the right. Nothing moves; the number changes.
- The keyboard starts on the button that does it, which answers nothing for the first 377 ms,
  so a double press does not go through. Escape and Cancel stop it; a click beside the card
  does nothing. Locking and sleep stop it too.

EMOJI PICKER (mockup 68) (owner, 2026-12-22; "Emoji picker: in place, states, how it works,
with dimensions")

- 377 x 404, radius 21, padding 13. Glass: the page tone at 80% (dark #15191C) over blur 55
  at saturation 135%; its edge and shadows: "THE EDGE OF THE GLASS". DM Sans. The light
  values are PROPOSAL.
- Search: 34 high, radius 8, the overlay at 8%, padding 0 10, gap 10, the glyph 15, the text
  13/500; Clear 21 x 21 with a glyph of 13 while there is text. "Search emoji", on the last
  tab "Search characters".
- The list, 5 under it: a section's name 29 high, 6 from the left, 13/600 secondary; nine
  across, cells 39 x 39, no gaps, radius 8; emoji 25, characters 21/500. The chosen cell has
  the overlay at 12% and a hairline (the outline rule). Search results: 8 above, no section
  names, no tab chosen.
- Tabs: a line of the overlay at 8% above, padding 5 13 8; eleven, 32 x 34, radius 8, glyphs
  17, secondary; the chosen one the overlay at 12% and the text token. Recent, Smileys,
  People, Animals and nature, Food and drink, Travel, Activities, Objects, Symbols, Flags,
  Characters. The glyphs are Tabler's (one icon set), not the mockup's own.
- Skin tones: a strip under the cell, 5 before its left edge and 2 below it, kept inside the
  picker; padding 5, radius 13, the popover token, an edge of white 14%; six cells of 39, the
  last used one chosen. The name: 25 high, padding 0 10, radius 8, centred under the cell,
  after 0.5 s. Holding opens the tones after 0.4 s (PROPOSAL).
- Nothing found: "Nothing for “…”" 17/600, "Try a feeling, a thing or a colour." 13
  secondary, centred.
- Place: 8 below the text cursor's line (above it when there is no room), its left edge 13
  before the cursor, 13 from the display's edges. Beside the pointer the same way. In the
  middle when there is nothing to type in; what is picked is then copied and a notification
  says so ("Party popper copied", "Ctrl+V puts it where you want it", the emoji as its
  picture).

DISK MAP (design 69, and the row on Storage from design 42) (owner, 2026-12-22;
"Settings folders by size, with dimensions"; renamed Disk Map by the owner, 2026-12-23)

- The row on Storage: a card of its own between "What is using it" and "Free up space", 13
  under the card above; 55 high, padding 0 16, gap 13, the four squares 17 secondary,
  "Disk Map" 13/500, "A map of every folder and file on this disk" secondary, "Open"
  secondary and a chevron 13. An other drive's row has the chevron and opens its own map.
- Header: back, "Storage" and "Disk Map"; "Counted 2 minutes ago" secondary and Count
  again, 34 x 34, radius 8, the overlay at 8%; while counting "Counting" and Stop.
- "Show all files" (PROPOSAL): a plain button 34 high in the header, before Count again, and
  in the row under the map when "Could not look inside" is chosen; in a page under 480 wide
  it leaves the header for the row of the whole disk. The note beside it goes under 569.
  While the password is asked for: "Waiting for the password" and Stop. Refused: one
  sentence in the row under the map. With everything counted the button goes and the grey box
  is "What the disk keeps for itself".
- The way, 13 under: 34 high, names 13/600 (at most 144 wide, PROPOSAL), chevrons 13; the
  last one the text token, the others secondary and pressable. Right: the kinds as toggles
  34 high, radius 8, padding 0 9, gap 8, a square 9 x 9 of radius 3. Pressed: the overlay at
  12% and the text token; the other kinds' boxes at 28%.
- Colours: apps teal, photos and video blue, documents purple, system amber (the accents),
  other #9AA3AA (`sash_theme::MAP_OTHER`). A box is its kind at 46% over the raised surface;
  a folder that shows what is in it 17%; a folder of no kind the text token at 6%.
- The map, 8 under: the page's width x 480. Boxes are squarified, the biggest top left; 2
  between them, 3 inside a folder; radius 8 at the first level, 5 inside, never more than
  0.236 of the shorter side (PROPOSAL). A folder's row 24 high: the name 13/500, 8 in, the
  size 400 at 72% when it fits. A box: the name 8 in and 4 down, the size under it at 76%;
  no text in a box too small for it. Three levels; a folder opens from 55 x 55 (PROPOSAL);
  what would be under 8 px is joined ("12 smaller files"). A folder holding one folder that
  is nearly all of it is shown as one ("sash/target"; 95%, PROPOSAL).
- Under the pointer: a 1 px line of the text token at 70%, and the name, size and place on
  the popover token, radius 8, padding 8 10, 13 right of and 21 under the pointer
  (PROPOSAL). Chosen: a 2 px line of the text token.
- The row under it, 11 below: 60 high, radius 13, the raised surface with the hairline, a
  glyph 17, the name 13/600, a line secondary, the size 17/600, buttons 34 high.
- The list, 8 below: rows 39 high, padding 0 8, gap 13, radius 8; the name 210, a bar 5 high
  of radius 3 in pieces by kind (1 between, at least 2), the share 44, the size 66/500, a
  chevron 17 for folders. At most 34 rows (PROPOSAL). Chosen: the overlay at 12%.
- The menu: 233 wide, padding 5, radius 13, rows 34 high of radius 8, padding 0 10, gap 10,
  glyph 17, the key secondary at the right.
- "Still counting": 17/600, and how much is left at 76%.
- Motion: into a folder its box grows to fill the map in 233 ms on the design's curve, back
  out the other way; at once with Animations off.
- Any size: the page is up to 1220 wide (PROPOSAL; the design's 912 at its window). In a
  short window the map gets shorter, to 233, then the list goes when under two rows fit. The
  kinds move under the way, the buttons under the row and the bar goes where there is no
  room (all PROPOSAL).
- Contrast: the size at 76% on a dark box is 4.02:1 on teal, 4.36:1 on blue and 3.94:1 on
  amber, under 4.5:1 (the design's value; for the owner). Names are 4.9:1 or more. The light
  values are PROPOSAL.

## TERMINAL (owner, 2026-12-26, from the design 91; logical px at 1x)

Steps 1 and 2 of docs/terminal-investigation.md: tabs, search and links are here. What the design
shows of splits, marks, settings, the drop-down and a tab dragged out comes with their steps.
Values marked PROPOSAL are not in the design.

- The window: 826 x 570 as it opens (100 columns, 30 lines), at least 280 x 120, corners 13.
- One sheet of glass from edge to edge, blurred as every glass window: sheet dark #15191C at
  90%, sheet light #F3F6F9 at 92%; it follows Transparency; solid with the glass effect off. The
  bar has the sheet's own tone, no line under it.
- Text: JetBrains Mono, 13 at first, on a cell of 8 x 17 at that size (0.6 and 1.302 of the
  size, each rounded to whole device pixels), bold 700, no ligatures, 13 of padding on every
  side. Size 8 to 34 in steps of 1 (PROPOSAL), for the window only until the app has settings.
  White 92%, in light #1B2126.
- The sixteen colours (cyan is the accent as it is set; these are teal's):
  - Black dark #2B3238, bright #9AA4AB; Black light #1B2126, bright #59626A
  - Red dark #F2879B, bright #FFA9B8; Red light #B4233F, bright #A31C37
  - Green dark #8FCF9A, bright #AEE3B6; Green light #2A6A39, bright #1F5C2E
  - Yellow dark #E8C07A, bright #F6D79B; Yellow light #7A5200, bright #6B4700
  - Blue dark #7FB0F5, bright #A5C8FA; Blue light #1F5FB8, bright #174F9E
  - Magenta dark #C3A6F5, bright #D9C6FA; Magenta light #7A3FB0, bright #692F9E
  - Cyan dark #5EC4BE, bright #8ADAD5; Cyan light #0B6E6E, bright #075C5C
  - White dark #C9D0D5, bright #FFFFFF; White light #4C555C, bright #12171B

  All of them but dark Black, which is for what is behind text, keep 4.5:1 on the sheet over
  black and over white. The other 240 are the usual cube and greys. Faint text is at 62%
  (PROPOSAL).
- Selected: selected text dark the accent at 34%, selected text light the accent at 24%.
- What a search found: found #E8C07A at 30%, and the one it is at solid, the letters #1B2126 (the
  same in light: PROPOSAL).
- The cursor: a line 2 wide in the text's colour, an outline of the cell while the window is not
  in use; it does not blink. A program may ask for a block or an underline.
- The bar ("WINDOW BAR"): with one tab, in the middle the folder the shell is in, or the program
  that runs; with several, the tabs instead ("WINDOW BAR" has their sizes; at most 34, PROPOSAL).
  At the right "New tab" (a plus), also with one tab, and the menu: New tab, New window, Search,
  Clear, Text size. In a tile the row is always there too, with one tab as with several (owner,
  2026-12-26: "always a plus like in files"; the design had it only with several tabs): the same
  things at the same places, without the window's buttons. In a full screen as well ("WINDOW
  BAR"). In a tile narrower than 167 the name gives way to the plus (PROPOSAL); under 127, or
  under about 240 to 275 while the lock or the shield shows, the plus is in the menu only. It
  says too:
  - before a tab's name: a ring of 13 (a circle in white 12% and the first 62% of it in the
    accent, 1.7 thick) while a program runs that does not fill the screen; it stands still
    (PROPOSAL). On another computer (ssh) the server glyph of 15 and that computer's name;
  - a password is typed: a lock and "Hidden as you type";
  - an administrator's program runs: a shield and "Administrator", the bar #7E2036 in both
    appearances, on it white 92% and white 62%. With both, the lock's words on the red.
- Search (Ctrl+Shift+F): a box 8 from the right and 8 below the bar, 44 high, corners 13, padding
  0 5 0 13, gap 3, Files' pill with a shadow of 34 at 8 down: the glass 17, the field 110 and 8
  before it, "2 of 3" in the secondary text (counted from the top; "None", PROPOSAL), then "The
  one before", "The next one" and "Stop searching", 28 square, corners 8, glyphs 17. On a narrow
  window the field gives way, then the count (PROPOSAL). It starts at the last place (PROPOSAL):
  Enter and Up go to the one before, Shift+Enter and Down to the next, Escape stops. Small letters
  find capitals too, a capital only itself (PROPOSAL).
- Links and paths: with Ctrl held the one under the pointer is underlined (3 below the letters),
  and under it a box 28 high, padding 0 10, corners 8, Files' pill, a shadow of 21 at 8 down,
  13/400: "Ctrl and click opens it in Text Editor, line 57"; for the web the address it really
  leads to (PROPOSAL). Ctrl+Enter in the search opens the link it is at (PROPOSAL: the way
  without a mouse).
- Files dropped on the text: their paths are typed, with quotes when they need them, and no Enter.
- At the bottom, 13 above the edge, in the middle: "Back to the bottom" (34 high, fully round,
  padding 0 13 0 10, an arrow of 17, gap 8, 13/500) while the view is further up; "The shell has
  ended" (44 high, padding 0 5 0 17, gap 13) with "Start again" (accent, 600) and "Close" (white
  8%), 34 high, padding 0 13, 5 apart. Both on Files' pill (its fill, line and shadow). The text
  size shows there as a number while it changes; "The shell could not start", "A program copied
  text", "This cannot be pasted", "This cannot be typed", "There is no link here", "There are too
  many tabs" and "The program is not reading" too (PROPOSAL), for 1.6 s
  (PROPOSAL). On a narrow window the words take more lines (PROPOSAL).
- Questions, on Files' card (377 wide, padding 21, corners 21) right under the bar, with black
  45% over the text and not over the bar; the keys start on Cancel:
  - "Paste 2 lines?", when lines would run as they are pasted or one has "sudo": "They run as
    soon as you paste them, one as administrator.", then the first 5 lines (PROPOSAL) in
    JetBrains Mono 13 on 17 in a box with corners 8 and padding 8 13, "sudo" in the danger
    colour, "and 3 more lines" below (PROPOSAL); quoted lines dark black 28%, quoted lines
    light black 6% (PROPOSAL). Cancel, Paste.
  - "Close this window?", when a program runs: "**cargo** is still running and will be
    stopped." Cancel, Close (in the danger colour, not filled). With several tabs it names what
    runs in all of them: "cargo and vim are ...", "cargo, vim and 2 more are ..." (PROPOSAL);
  - "Close this tab?", the same way: Cancel, Close tab. With nothing running a tab just closes.
- The menu on the text (right click, the Menu key): Copy, Paste, Search, Open this folder in Files.
