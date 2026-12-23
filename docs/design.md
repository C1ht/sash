SASH DESIGN SPEC (frozen 2026-11-07, from the design canvas)

Scale: Fibonacci 1 2 3 5 8 13 21 34 55 89 144 233 377 610 987 1597.
Radius = min(shorter side x 0.236, 21). Exceptions set by hand: dock and
launcher panel 34; resizable windows 13. Inner radius = outer radius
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

Type: Manrope. Ramp 13 (secondary, labels, titles), 17 (body, rows),
21 (search, dialog titles), 34 (display). Weights 400/500/600. Section
headers 13/600. Clock 17/500 tabular, date 13/400. Terminal 13 on 17.

Gaps: outer 13, inner 8 (each interior edge insets 4), everywhere:
tiling, snap zones, maximize. Fullscreen none. Dock margin 13, dock zone
13 + 97 = 110 from the screen edge (at the default icon size; `dock.icon_size` changes
it, `dock.autohide` reserves none); windows start 123 from the screen
edge (zone 110 + outer gap 13), so 13 px from the dock. Every tile is a
fully rounded rectangle with a hairline on all edges (the old corner rule
and the no-border-on-screen-edge rule are removed). Minimum tile 233 x 144.

Windows: bar 34 (buttons 34, order close, maximize, minimize; glyphs 15 at
2 px; hover square 21, radius 5; title centred, 13/500 focused, 13/400
not; no hairline under the bar). Focus is shown by bar tone (#15191C
focused, #1B2024 not), outline, shadow and inactive dim, never a coloured
outline. Tiled windows have no bar.
Outline at fractional scales (PROPOSAL, Scale S1, 2026-12-17): the window outline is
one physical pixel at every scale; where the 1 px (logical) border band is wider than a
pixel (scales 1.5 to 2) the rest of the band is the bar's tone, under the outline;
rounded and square windows alike.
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
indicators, sash-ui's tween), 233 ms for things that travel (windows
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

Dock (PROPOSAL, owner 2026-12-16, `dock.icon_size`): the icon size is a setting,
34, 44, 55 (default), 72 or 89, called Extra small, Small, Medium, Large and Extra large
in Settings (owner, 2026-12-22; the words get 89 beside the slider, PROPOSAL); the tile is the icon, the dock is icon + 2 x 21 thick
and its zone 13 more (76/89, 86/99, 97/110, 114/127, 131/144); padding, gap, margin,
radius 34, separator, badge and the right zone keep their sizes. The values below are
at the default size.
Dock (PROPOSAL, owner 2026-12-16, `dock.autohide`): hiding, it reserves no zone and
sits off its edge; a 1 px strip along the edge brings it back; it hides 377 ms after
the pointer left it (unless a menu, a popover, the launcher or a drag holds it) and
slides across its edge in 233 ms on the motion curve (at once with Animations off).
Dock (PROPOSAL, W2, 2026-12-16, workspaces): in the right zone after the tray, a
capsule as the tray's (34 across, radius 13, fill 8%, ends 8, gap 8) with a chip per
workspace in use: 21 square, radius 6, the number 13/600; the shown workspace's chip
the accent fill with the on-accent text, the others no fill and the secondary text;
then a + chip (the glyph 15, secondary) for the empty workspace at the end (absent
while that one is shown: it has its number). A click shows that workspace. The dock
lists the windows of every workspace; an app (or a window tile) whose windows are all
on other workspaces shows a hollow dot, a 5 px ring of 1 px in the running dot's
colour, instead of the filled one; a click on it shows its workspace.
Dock: 97 high (55 icon + 2 x 21), radius 34, gap 8, one separator, then
minimized windows (dimmed icon plus a 21 px window badge), tray glyphs
24 px at 1.75 stroke, clock. Indicators: none (not running), 5 px dot
(running), 21 x 5 accent pill (focused; also launcher open). Position is
a setting: bottom, left or right, per monitor. Side docks stack
vertically, indicators on the outer edge, launcher opens beside the dock,
vertically centred.

Launcher: 987 x 610, radius 34, padding 34, glass B. Search 55 high,
radius 13, text 21. Content area 377: pinned grid of 5 columns (cells 124 x
152, icons 89 radius 21, labels 13), headers 13/600; Recent plate 233 x 377
radius 21 padding 21, rows 55 (icon 34 radius 8, name 17, time 13); footer
pills 34 high radius 8, 55 above them. Selection: 8% cell fill. Keyboard
focus: 2 px accent ring 3 px off the icon. Bottom dock: centred, 21 above
the dock. No shadows on icons.

Icons (STAND-INS, a designer must replace them): ink plate gradient
#1A1D21 to #0D0D0F, inner edge white 10%, top highlight 14%, glyph stroke
8 at 89 px, two tones white 96%/45%, no accent colour. The browser icon
is the logo (white ring on #0D0D0F). Chrome glyphs: Tabler (MIT) at 1.75 px.

Wallpaper: native 5120 px wide or more, cool graphite/teal family; a
separate light default. Cover-fit, never stretched.

Open: dock-on-side details beyond the mirror; the browser draws its own
tab strip under our 34 px bar (keep both for now); cursor size default 24,
now a setting; light glass B; real icon set.

PANELS (owner, 2026-12-12, from the mockups 08, 09, 11, 12, 13; these
values supersede the lines above where they differ; all logical px at 1x)

Glass (replaces Glass B; Glass A is the chosen look after all): tint
#15191C at 82%, blur 55, saturation 110%; inner edge white 8%, outer edge
black 8%, top highlight inset 1 px white 10%; shadow 0 1 2 black 20% +
0 21 55 black 25%. Used by the dock, the launcher, quick settings, the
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
their tokens.

Glass settings (owner, 2026-12-15: three choices each, not sliders; in Settings >
Appearance, Transparency under Blur strength): Transparency (the closed list's
"transparency", key `transparency`): Low, Medium (default), High, the tint at 82%,
62% (the tint above) and 42%; it changes the tint of every glass surface, the glass
windows' bars and the volume indicator. Blur strength (`glass.blur`): Soft 34,
Medium 55 (default), Strong 89. Low, High, Soft and Strong are a PROPOSAL.

App icons (owner, 2026-12-15, from sash-app-icons.zip; they replace the stand-ins
for Sash's own apps): Files, Software (store), Text Editor and Settings, full colour
with their own rounded background, drawn as given (no plate, no tint) in the dock
and the launcher. The zip's terminal icon has no Sash app and is not bundled; its
photos, system monitor, calculator and calendar icons came with Gallery, the System
monitor, the Calculator and Calendar (sash-ui/icons/apps). Software's and Settings' were replaced by the
owner's new store.svg and settings.svg (2026-12-23).

Shared tokens added: tertiary text white 45% (hints, sidebar values and
group headers, Settings notes); faint text white 38% (week numbers);
divider white 12%; text on accent fill #0B1F1E (dark, replaces #14181B)
with its secondary at 72%; accent presets (dark) #5EC4BE (default),
#6EA8FE, #A78BFA, #F2879B, #E8B04B, #7BD389, #F0865C, #C9CFD4 (light
values not drawn yet). Ramp addition: 11 (week numbers only). Chrome glyph
stroke 1.8 at 24.

Launcher (owner, 2026-12-12: smaller than the mockup, every part on the
ramp; 2026-12-13: a little larger again, so it is wider than a dock with a few
apps; 843, 712 and 97 are scaled or summed, not ramp values): 843 x 712,
radius 34, padding 21, glass. Changed from the list below: cells 97 high
(padding-top 8, icon 55, the 34 caption), width shared by 6 columns; the
section gaps 21 (search to header, grid to "Recent files", rows to divider,
divider to footer); rows 396 wide; the search field 801 wide (the width less
the padding).
The rest is unchanged. The mockup's values, kept for reference:
Launcher: 987 x 885, radius 34, padding 34, glass.
- Search: 919 x 55, radius 13, fill white 8%, padding 0 13 0 21, icon 21,
  gap 13, placeholder "Search apps and files" 21/500 at 62%; hint chip
  "Type to search" 29 high, radius 8, 1 px outline white 12%, padding
  0 10, 13/400 at 62%.
  - Every text field, focused (PROPOSAL, 2026-12-14): the caret, 2 wide and the
    middle 40% of the field's height, in the accent, after the text; in an empty
    field at the start, over the placeholder, so a focused field shows before
    anything is typed.
- Header row 34 below the search: 34 high, "Pinned" 13/600 inset 8;
  "All apps" button 34 high, radius 8, fill 8%, padding 0 13, 13/400.
- Pinned grid 8 below: 6 columns x 3 rows, cell 146.5 x 142, gap 8; cell
  padding-top 12, icon 89 (radius 21), gap 10, label 13/400. Selected
  cell: fill 8%, radius 21; unselected: no fill.
- "Recent files" 21 below the grid: 21 high, 13/600 inset 8; rows 8 below:
  2 x 2, 455.5 x 55, gap 8, fill 8%, radius 13, padding 0 13, gap 13; icon
  box 34 radius 8 fill 8%, glyph 21; name 17/400; location · time 13/400
  at 62%.
  Superseded (owner, 2026-12-16, the launcher close-up 09): the icon is the file
  type's own, 34, from the icon theme (the one Files shows for that file), with no
  box behind it.
- Divider 21 below the rows: 1 px white 12%. Footer 20 below it, 34 high:
  avatar 34 (circle, accent at 20%, initials 13/600 in the accent), user
  name 17/400, gap 13; on the right lock, sleep and power: 34 x 34,
  radius 8, fill 8%, glyph 15, gap 8.
  Superseded (owner, 2026-12-16, the launcher close-up 09): on the right one power
  button only, 34 x 34, radius 8, glyph 15, fill 8% (12% while its menu is open).
  It opens the power menu above it, right edges in line, 8 apart: 208 wide,
  padding 5, radius 13, the popover token (#262C31) with a 1 px inner line at
  white 10%; rows Lock, Log out, a line, Sleep, Restart, Shut down; rows 34 high,
  radius 8, padding 0 10, glyph 17 (the chrome set's lock, logout, moon, refresh,
  power), gap 10, label 13/500; the row under the pointer fill 8%; the line 1 px
  white 10%, 5 above and below, 8 in from the sides. Esc, a press outside or a
  row closes it; Up and Down move through the rows. Restart and Shut down still
  ask first, in the footer's place ("Restart now?" / "Shut down now?").
- The keyboard (owner, 2026-12-17; PROPOSAL): the selected item is the one with the
  keyboard focus, shown by sash-ui's focus ring (2 px accent, 3 off), no other style.
  From the search field Down selects the grid's first app; in the grid Left and Right
  move within the row, Up and Down a row (into a shorter row: its last app), Up from
  the top row back to the field, Home and End the first and last app, Page Up and
  Page Down a page of rows; All apps scrolls a row at a time to keep the selected app
  shown. Down from the grid's last row goes to the recent files (the left row under
  columns 1 to 3, the right under 4 to 6), then the footer; Up comes back the same
  way. Enter opens, the Menu key or Shift+F10 opens the app's menu, Escape closes, Tab
  and Shift+Tab go through the sections. Typing (Space and Backspace included) always
  edits the search: with an item selected, the first result is selected after it.
- Dragging an app out (owner, 2026-12-17; PROPOSAL): a press on an app that moves 8
  (the desktop's drag start) drags it, only while the desktop shows its items. The
  launcher gets out of the way at once (it closes when the drag ends); the drag
  picture is the app's icon at the desktop's 55, held by its middle, no badge; over
  the desktop the flashlight shows where it lands (folders are not targets); a drop
  there adds the shortcut on that cell, or the next free one. Anywhere else, or
  Escape, makes nothing. If the drag has not been heard of 144 ms after it took the
  pointer (it started over another app's window), the launcher gets out of the way
  then.
- Bottom dock: centred, 21 above the dock (unchanged).

Dock: hugs its content, centred, 13 from the screen edge; 97 high, radius
34, padding 0 21, gap 8, glass. First tile: the launcher glyph (no plate),
44 in the 55 tile (the mockups' four rounded squares, the last filled at
45%; drawn with the chrome set's layout-grid).
Icons 55. Indicators 8 below the icon: focused 21 x 5 radius 3 accent;
running 5 x 5 radius 3 white 62%; idle none. Separator 1 x 34 white 12%,
margin 0 9. Minimized: icon at 50%, badge 21 x 21 radius 6, fill #15191C,
inset 1 px white 14%, offset -5 right and bottom; in it the mockup's
window glyph white 85% (an 8 x 8 square, radius 1.8, stroke 1.5, in an 11
box). Right zone, its items 25 apart (a 9 spacer in the dock's 8 gap):
tray capsule (only with tray items) 34 high, radius 13, fill 8%, padding
0 8, gap 8, icons 21, first in the right zone; in it the up-chevron 13 at
62% (the secondary token) before the icons. PROPOSAL (T1): the chevron
shows only when some items are not in the capsule (owner: "more than 3";
Passive items count, see docs/plan.md); on a left or right dock it points
away from the screen edge; the capsule shows at most 3 icons. The mockup's
chevron has stroke 2.4; Tabler's chevron-up (used) has stroke 2, as every
chrome glyph. PROPOSAL (T2): a tray item's menu uses the dock's menu style;
the check glyph (15) before a chosen check or radio entry, chevron-right before
an entry with a submenu, a Back row with chevron-left first in a submenu. The network glyph 21; the volume glyph 21; the
clock 72 wide, centred, 17/500 + 13/400 at 62%. The network and
volume glyphs open quick settings; the clock opens the calendar.
Superseded (owner, 2026-12-16, the bottom dock close-up 10): the network and volume
glyphs become one status button, 55 x 55, radius 13, that opens quick settings: no
fill at rest, the hover under the pointer, 12% while quick settings is open. Network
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

Dock popovers (quick settings, calendar): 377 wide, padding 21, radius 21,
glass; 8 above the dock zone (118 from a bottom screen edge), centred on
the control that opened them, kept 13 from the screen edges.

Quick settings, top to bottom:
- Tiles, 2 columns, gap 8: 55 high, radius 13, padding 0 13, gap 10,
  glyph 21, title 13/600, state 13/400. On: accent fill, #0B1F1E text,
  state at 72%. Off: fill 8%, title 92%, state 62%. Wi-Fi, Bluetooth,
  Do not disturb, Dark mode, Microphone, Keep awake.
- 13; volume: a 34 high bar, radius 13, fill 8%, accent fill to the level
  (radius 13), glyph 20 at 10, 7; beside it a 34 x 34 radius 13 output
  button (chevron 15). 8; brightness: the same bar with the sun glyph 20.
- 13; (media card: not built, no media source).
- 13; footer: "All settings" 34 high, radius 8, fill 8%, padding 0 13,
  gap 8, glyph 15; on the right lock and power, 34 x 34 radius 8 fill 8%,
  glyph 15, gap 8.

Calendar:
- Header: time 34/500 (line 1.1); date 13/400 at 62%, 4 below; on the
  right "Week N" and the time zone city, 13/400 at 62%, right aligned.
- 13; divider 1 px white 12%; 8; month row 34 high: month and year
  17/600, previous and next glyphs 13 apart.
- Grid of 8 columns (week number, Monday to Sunday), rows 34: weekday
  initials 13 at 62%; week numbers 11 at 38%; days 13; today a 34 circle,
  accent fill, #0B1F1E 13/600; a day with events a 4 x 4 accent dot 3
  from the cell bottom.
- 13; agenda card: radius 13, fill 8%, padding 8 13; "Today" 13/600; rows
  55: accent bar 3 x 34 radius 2, gap 13, title 13/600, detail 13 at 62%,
  time 13 at 62%.
- 13; footer: "Open Calendar" 34 high radius 8 fill 8% padding 0 13 gap 8;
  on the right "Date and time settings" 13 at 62%.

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
- Page card: margin 8 8 8 0, radius 10, page colour, 1 px hairline, shadow
  0 1 2 black 25%; padding 29 34; content at most 780 wide, centred.
  Title 21/600; description 13/400 at 62%, 2 below. Section header 13/600,
  21 above and 10 below, with an optional note 13/400 at 45%, 8 after it.
- Power page (owner, 2026-12-16), PROPOSAL: the existing section header, grouped rows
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
  - Users: your card a group row 34 higher than a row, avatar 55 (initials 17/600 on
    the accent at 22%), name 17/600, "Administrator, logged in" secondary, "Change
    picture" a plain button; the full name field 233 wide with Save (accent); other
    people's avatars 29; the add row's glyph on the pressed overlay. The picture
    chooser is the lock screen gallery's grid (the same cells), SVGs left out.
  - Privacy: rows with a 15 glyph before the title (Location, Camera, Microphone,
    Screen) and a trailing count ("1 app", "Off"); read-only rows end in a value 13/400
    secondary, a check glyph in the accent before an "On" value.
  - Storage: the hero is a group with padding 16 and gap 13: the used size 34/600,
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
  - About: the Sash card a group row 55 higher than a row, padding 0 21, gap 21, the
    word "sash" 34/600, the version 13/500, Copy details a plain button.
  - Keyboard and mouse: step settings (repeat delay, repeat rate, pointer speed) as
    the slider with its value (sash-ui's); a missing device's section header carries
    the note "None connected" and its rows are muted and disabled.
- Authentication prompt (polkit P1), PROPOSAL: a full-screen overlay dimmed with
  black 55% (sash-theme SCRIM, both appearances); a card 377 wide, radius 21,
  padding 21, rows 13 apart, the chrome surface; title 21/600 "Authentication
  required"; the message 13/500 in at most 3 lines; "Asked by", "Whose password" and
  "Password for" 13/400 secondary; whose password as buttons (the chosen one accent,
  at most 4); the password field with dots; the helper's messages 13/400; Cancel and
  Authenticate (accent) at the end of the last row.
- Keyring dialog (secret service K1, 2026-12-22), PROPOSAL: the authentication prompt's
  overlay and card (377 wide, padding 21, radius 21, rows 13 apart, the chrome surface).
  The keyring service's title 21/600 in at most 2 lines, its message in the label style
  (3 lines), its explanation small and secondary (5 lines); the password field with dots,
  a second one ("Type it again") for a new password; an extra choice as small words (2
  lines) with a toggle at the end; what went wrong, or "Checking", small and primary (3
  lines); Cancel and the service's own word (accent) at the end, 8 apart.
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
- Displays, brightness (owner, 2026-12-20), PROPOSAL: after Orientation (one display or
  several) a Brightness row: the title and, as its detail, how it works: "Changes the
  display's own brightness" (DDC/CI or a laptop's backlight), "Dims the picture; the
  display's own brightness is not changed" (Sash's colour ramp) or "This display does
  not accept brightness changes" (then "Not available", 13 muted, at the row's end).
  Otherwise the percentage ("70%", 13 secondary, right-aligned in 34) then a slider 233
  wide (as Warmth) of 21 stops, 5% each, never under 5; while the shell has not read a
  monitor yet "Reading…" (13 secondary) stands in for both. No new colour, size or
  radius.
- Accessibility page, PROPOSAL (2026-12-20, step A2): in the System group after Keyboard
  and mouse, the Tabler "eye" glyph (the set has no accessibility glyph bundled); title
  "Accessibility", description "Help with seeing the screen."; one section "Seeing" with
  one grouped row, the Screen reader switch (detail "Orca reads out what is on the
  screen. Super+Alt+S turns it on or off anywhere, also on the lock screen", or, when
  sash-wm says Orca is not installed, "Orca is not installed. Install the orca package,
  then turn this on"; the switch stays). No new colour, size or radius: the grouped rows'
  values below.
- Identify, PROPOSAL (2026-12-16): the shell shows the display's number for 2 s: a
  card 144 x 144, radius 34, in the volume indicator's glass (opaque chrome with the
  glass off), the number 89/600 centred; centred on the screen on the top layer, no
  keyboard, no input; it fades in 120 ms and out 200 ms as the indicator (at once with
  Animations off).
- Theme cards: three, gap 21; preview 131 high, radius 13, 1 px hairline,
  selected 2 px accent; radio 17 (off: inset 1.5 px white 45%; on: accent
  with a check), label 13/500 at 62% (selected 13/600 at 92%), 10 below,
  gap 8.
- Accent swatches: 29 circles, gap 13, padding 4; selected: a 2 px ring of
  the page colour then 2 px of the accent, with a check.
- Grouped rows: a card of radius 13, raised colour, 1 px hairline; rows 55,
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
  offers Manrope at 13, 14 and 15 px. A picker in place opens its choices
  below its row (superseded for every other choice by the dropdown and its menu,
  mockups 40 to 47). The theme cards
  draw a small window in each appearance's tokens over the stand-in
  wallpaper (the mockup's preview gradients are not in this spec).
SETTINGS, mockups 40 to 47 (owner, 2026-12-16): the shared values of the redesign.
Every page uses them; the mockups' sample text (names, networks, fonts, counts) is
sample data, and the mockups' chrome font (DM Sans) is not taken: Settings keeps
Manrope.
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
- Section titles and grouped rows: as above (13/600, 21 above, 10 below; rows 55).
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
- Segmented control (mockup 41): 34 high, white 8%, radius 8, padding 0 3, gap 2;
  segments 28 high, radius 6, padding 0 12, 13/500; the chosen one white 12% with
  the primary text, the others 62%. One tab stop, the arrows move. A setting of up to
  three values is segmented (Dock position, New windows, Blur strength, Transparency,
  Night light, Warmth, Cursor size), more a dropdown.
- Slider with its value: 291 wide, the slider then the value 48 wide, 10 apart,
  right aligned, 13 at 62%.
- Buttons: 34 high, radius 8, padding 0 16. Plain: white 8%, 13/500. Accent: the
  accent with a 1 px accent ring, text on the accent fill 13/600. Danger: the danger
  at 16% with its ring, danger text 13/600.
- Dialog (mockups 43, 44): the window dimmed by the dialog scrim; a card 440 wide,
  padding 26, radius 21, the popover colour, a hairline ring, centred; title 21/600;
  message 13 at 62%, at most 3 lines (line height 1.5: 3 between lines), 8 below the title and 21 above the content;
  content 13 apart; buttons 96 wide, 10 apart, at the end of the last row, 26 below
  the content: Cancel (plain) and one action (accent, or danger for one that cannot
  be undone). The window under it takes no input; Escape is Cancel.
- Checkbox: 17, radius 5; on: the accent with a check 12 in text on the accent fill;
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
- Sub-page header (mockup 47): a back button 34 x 34, radius 8, white 8%, a chevron
  left 15, named "Back to <page>"; 13 after it the page's name 13 at 62% over the
  sub-page's title 21/600; the content 21 below. A row that opens a sub-page ends in
  its value (muted) and a chevron right 15 at 62%.
- Wallpaper thumbnails: 89 high, radius 13, gap 13, padding 4; selected:
  2 px page ring then 2 px accent; others 1 px hairline.
- Lock screen page (owner's mockup 46, 2026-12-16): the title's line "What you see
  before you unlock. The login screen follows it."; 21 below it a live preview, the
  content's width and a 5120 x 1440 screen's shape (780 x 219), radius 13, a hairline,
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
  per region (34 high, radius 8, the chosen with a 2 px accent ring and a check; "Other"
  for UTC); "City" with the region, its cities as chips 4 a line, 6 lines a page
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

FILES (owner, 2026-12-13, from the mockup 15; logical px at 1x)

The window: the mockup draws 1500 x 960 with its own 47-high top row (window
buttons and tabs). Sash keeps its server-side bar (owner: option A), so the window
is 1500 x 947: the bar 34, then the content 913. Window glass as Settings
(radius 13, glass; the glass-off surface when the window has no blur). The tab row
(47 high: tabs 34 high radius 8, the active one white 12% with a 19 px close
button of white 8%, the others text only at 62%; a 34 x 34 "+" of white 8%) comes
with tabs (F3).
  Tabs as built (F3): the row padding 0 13, gap 8; a tab's label 13/500 (92% shown,
  62% the others), padding 0 13 (0 8 on the right of the shown tab, before its close
  button), the close glyph 13 at 62%; the shown tab has a close button only when
  there are two or more. PROPOSALS (the mockup shows widths only for its own titles):
  a tab is at most 233 wide (the sidebar's width), the tabs share the row when it is
  narrower (at least 34 each); at most 13 tabs, then "+" is disabled.
  Other drives as built (F3): under System, each as the System row (the eject
  button inside the row, at its end); a mounted drive has the usage bar and "212 GB
  free"; PROPOSAL: a drive not mounted yet shows "64 GB, not opened" (13/400 at 58%)
  where the bar would be.
- Toolbar 55 high, padding 0 13, gap 8, a hairline below. Buttons 34 x 34,
  radius 8, white 8%, glyph 17 (24 grid, stroke 1.8): back (92%), forward (62%
  when it has nowhere to go), search, the list view and grid view (the chosen one
  white 12% with a 1 px inner outline white 14%, glyph 92%; the other glyph 62%),
  the details pane (chosen as the view buttons), the menu. The path: a field
  filling the rest, 34 high, radius 8, white 8%, padding 0 13, gap 8; parents
  13/400 at 62%, a chevron 13 (stroke 2.2) at 58% between, the current folder
  13/600 at 92%.
- Sidebar 233 wide, padding 5 10 13 13, on the glass. Group headers
  ("Favourites" padding 8 10 6, "Devices" padding 16 10 6) 13/600 at 58%. Rows 34
  high, radius 8, padding 0 10, gap 10, glyph 17, label 13/500 at 62%, a trailing
  value 13/400 at 58%; selected: white 12%, label 92%. Favourites: Home, Documents,
  Downloads, Pictures, Recent. A drive: the row (padding 0 10 8 around it), then a
  usage bar 3 high radius 2 (track white 12%, the used part in the accent), then
  "212 GB free" 13/400 at 58%, 6 below the bar; a removable drive has an eject
  button 21 x 21, radius 11, white 8%, glyph 13. Trash at the bottom.
- Content: the page colour (#1D2226) with a hairline on its left.
  - Grid: padding 0 13 13; headings ("Folders", "Files") 13/600 with the count
    13/400 at 58%, gap 8, padding 13 8 5. Cells at least 134 wide (columns fill
    the width), gap 8, radius 13, padding 13 8 10, gap 8; the icon 64, the name
    13/500 on at most two lines (line 17, cut with an ellipsis), the size 13/400
    at 62%. An image's thumbnail fits 64 x 46, radius 4.
  - List: padding 0 8 13. Header 44 high, padding 0 13 0 47, gap 13, 13/600, a
    hairline below and 5 under it; Name (with the sort arrow, glyph 13), Modified
    170 wide, Size 90 wide right-aligned. Rows 34 high, radius 8, padding 0 13,
    gap 13, icon 21, the name 13/500, the date and size 13/400 at 62%.
  - No "Compact" button (removed by the owner, 2026-12-14; a remembered
    compact=on is ignored).
  - Selected item: white 12% (PROPOSAL, as the sidebar; the mockup's selected
    cell styles are not in its markup).
- Details pane 280 wide, padding 21, a hairline on its left. The preview 212 high,
  radius 13, white 8%, the picture centred (PROPOSAL: a thumbnail for images,
  else the type icon at 89; the mockup draws stand-in pages). The name 17/600, 16
  below the preview, line 1.3; the type and size 13/400 at 62%, 2 below; a
  hairline, 16 above and 8 below; rows padding 8 0, gap 13, line 1.35, the label
  13/400 at 62%, the value right-aligned 13/400 at 92%: Location, Modified,
  Dimensions (images), Permissions, Owner ("you" for the user's own files). Then,
  13 below, "Open" (34 high, radius 8, the accent fill, text on accent 13/600)
  and a 34 x 34 menu button of white 8%, gap 8.
- Status bar 34 high, a hairline above, padding 0 21, 13/400: "16 items, 1
  selected, 1.2 MB" at 62% on the left, the hint at 58% on the right.
- Light theme: not drawn (PROPOSAL: the same layout with the light tokens; white
  12% and 8% become the light overlays).
- The mockup's 58% (group headers, counts, trailing values, the hint) is drawn
  with the tertiary token (45%), as Settings' sidebar (PROPOSAL: one level fewer;
  the owner may ask for a 58% token instead).
- Behaviour the mockup does not show (all PROPOSAL, F1):
  - The window opens at 1500 x 947 (the compositor fits it to the output), at
    least 720 x 480 as Settings.
  - A double-click is two presses on the same item within 400 ms (GTK's default).
  - Scrolling moves whole lines (a list row, a row of grid cells or a heading): one
    line per 34 px of wheel or touchpad travel. Nothing scrolls by the pixel, so a
    folder of any size only builds the lines that show.
  - Thumbnails: PNG, JPEG and SVG files of at most 32 MiB, decoded on a worker
    thread with the wallpaper loader's checks, at most 256 kept in memory (the
    oldest go first), never written to disk.
  - A folder shows at most 100 000 entries; past that the status bar says
    "Showing the first 100 000". Hidden files (a name starting with ".") are not
    shown (no switch in F1). Recent lists the newest 89 files.
  - Dates as the mockup: "3 Apr, 09:24" this year, "3 Apr 2025" before (English
    names, as the clock). Sizes in decimal units as the mockup ("84 KB", "0.8 MB",
    "212 GB"): under 1000 bytes "n bytes", under 100 KB whole KB, then one decimal
    under 10 and whole numbers above. Folders show "n items". The details pane's
    Location is the parent folder with the home folder as "~", Permissions as
    "rw-r--r--", Owner "you" for the user's own files, else "root" or "user n".
  - The path: from "Home" inside the home folder, else from "System" (the root);
    at most the last 4 parents, earlier ones as one "…" crumb.
  - Search: the search button puts a search field (34 high, as the path) in the
    path's place; it filters the folder by name as typed; Escape or the button
    again closes it.
  - Typing a path (owner, 2026-12-16; values PROPOSAL): a click on the path's empty
    part (not on a crumb), Enter on the path or Ctrl+L puts the compact text field
    (as the search field: 34 high, radius 8, white 8%, padding 0 10, 13/400; no
    glyph; placeholder "Type a path") in the path's place, holding the folder's path
    ("~" for the home folder) with all of it selected: the selection is the Text
    Editor's (the accent at 35%), behind the text, the text's line high; typing
    replaces it, Backspace empties the field, an arrow, Home or End only ends it.
    Enter goes there ("~", "~/x" and absolute paths; a file opens its folder with it
    selected); a path that is not there, not readable or not a path says "There is
    nothing at that path", "This folder cannot be opened" or "Type a path starting
    with / or ~" as the message row's error, and the field stays; Escape, a click
    elsewhere or the keyboard leaving it brings the crumbs back. The field holds
    up to 4096 characters.
  - The menu button: a menu in the dock menus' style with Sort by name, modified
    or size, and ascending or descending (the list's header sorts too).
  - An empty folder says "This folder is empty", one that cannot be read "This
    folder cannot be opened", both 13/400 secondary, centred.
  - Keys: the arrows move the cursor (Shift extends the selection, Ctrl moves it
    alone), Space selects, Enter opens, Backspace goes to the parent folder,
    Ctrl+A selects all, Ctrl+F searches, Page Up and Page Down move a screen,
    Home and End to the first and last, Ctrl+L types a path (PROPOSAL, 2026-12-16),
    Alt+Left and Alt+Right go back and forward (also the toolbar's buttons: in a nested session Alt is Sash's
    modifier and never reaches Files).
- File operations (all PROPOSAL, F2; the mockup draws none of them, so every
  surface reuses a style already in this section or the dock's):
  - The menu: the dock menus' style (rows 34, the menus' padding and radius). On
    items: Open, Cut, Copy, Rename, Move to Trash; on the folder's background:
    New folder, Paste; in the Trash: Restore, Delete for good, and on its background
    Empty Trash. Opened by the right button, the Menu key (Shift+F10) and the
    details pane's 34 x 34 menu button (white 8%, gap 8 after Open, as the mockup).
    An entry that cannot act now is shown disabled (secondary text), never hidden.
  - The toolbar's menu button (the mockup's last button, named "Folder actions")
    opens the folder menu with New folder, Paste, then the Sort entries of F1.
  - Rename: the name becomes the compact text field (34 high, fill 8%, radius 8) in
    the item's place, holding the name with the cursor at its end (sash-ui's field
    has no selection yet); Enter renames, Escape or a click elsewhere keeps the old
    name.
  - The status bar is the message row (34 high, padding 0 21, as the status bar):
    - after an operation, "Moved 3 items to the Trash" (13/400 at 92%) and an
      "Undo" text button on the right (a text button: 34 high, radius 8, white 8%,
      padding 0 13, 13/500); it stays until
      the next operation (no timer);
    - a long operation (over 0.5 s): "Copying 3 items" and a bar 233 wide, 3 high,
      radius 2 (the drive's usage bar: track white 12%, done part the accent), then
      "Cancel" (the text button);
    - delete for good and Empty Trash ask in it, as the launcher's power confirmation:
      "Delete 3 items for good? This cannot be undone.", Cancel (text button) and
      "Delete" (the accent button); the only confirmations;
    - an error: its text (13/400 at 92%), no names in it; gone with the next
      operation.
  - A name already taken gets the next free one ("Report 2.pdf", "New folder 2"),
    never a question and never an overwrite.
  - Undo (Ctrl+Z, and the Undo button) goes back one operation at a time, at most
    34 kept: a trash is restored, a move or rename goes back, a new folder goes if it
    is still empty, copies go to the Trash (never deleted), a restore goes back to
    the Trash. Delete for good has no undo (hence its confirmation).
  - Drag and drop: a drag of the selection starts after 8 px of motion (the snap
    edge trigger's 8); dropped on a folder (an item, a sidebar place, the content's
    background) it moves within one file system and copies across file systems;
    Ctrl at the drop copies, Shift moves. A folder under the drag shows the selected
    style (white 12%). Cut and paste does every move a drag does.
  - The drag picture (PROPOSAL, 2026-12-15): what follows the pointer is the pressed
    item's grid picture (its thumbnail 64 x 46 radius 4, else its type's icon 64, as
    the grid draws it) on nothing (transparent), in a 72 x 72 picture: the item's
    picture at the bottom left, 8 (the grid's gap) left free above and to its right.
    Two or more items: the count on Software's accent badge (19 high, radius 10,
    padding 0 5, text on accent 13/600) whose top right is the picture's top right
    corner. The pointer stays on the spot of the item's picture it pressed (scaled
    to 64; the picture's middle when the press was off it, on the name or a list row's
    text).
  - Keys: F2 renames, Delete moves to the Trash (in the Trash: asks to delete for
    good), Shift+Delete asks to delete for good, Ctrl+C copies, Ctrl+X cuts, Ctrl+V
    pastes, Ctrl+Z undoes, Ctrl+Shift+N makes a new folder, Escape cancels a drag,
    a rename or a confirmation.
  - The clipboard holds the selection as text/uri-list (file:// URIs) and
    x-special/gnome-copied-files ("copy" or "cut", for other file managers); a paste
    takes local file:// URIs only.
- Favourites that can be changed (owner, 2026-12-17; the values PROPOSAL): kept in the
  shared GTK bookmarks file ($XDG_CONFIG_HOME/gtk-3.0/bookmarks). Home stays first and
  fixed; with no file the rows are Documents, Downloads and Pictures, as before.
  - A favourite is a sidebar row as the others: the standard folders keep their glyphs,
    any other folder the folder glyph; its label is the file's label, else the
    standard folder's name, else the folder's own name (client text). At most 34 show.
  - A favourite whose folder is gone stays: its glyph and label at the tertiary token
    and "Missing" as its trailing value (13/400 at 58%, as the sidebar's trailing
    values), so it never shows by colour alone; its name ends in ", missing".
  - Its menu (the right button, the Menu key): Move up, Move down, Remove from
    Favourites (each disabled where it cannot act). An item's menu gains "Add to
    Favourites" (folders only, disabled when every chosen folder is one already).
    Removing says "Removed from Favourites" in the message row with Undo (Ctrl+Z
    too), which puts it back where it was ("Put back in Favourites"); adding says
    "Added to Favourites" ("Added 3 folders to Favourites").
  - Alt+Up and Alt+Down move the favourite with the keyboard (it keeps it).
  - Dragging a favourite moves it: after 8 px of motion (as a file drag) its row shows
    the selected style and the insertion marker shows at the edge nearest the pointer
    between Home and Recent; the release puts it there; Escape, or the pointer leaving
    the window, leaves it where it was.
  - Folders dragged from the listing (or another app) onto the Favourites: within 8 px
    of the edge between two rows (Home's bottom to Recent's top) the marker shows and
    the drop adds them there (asked for as a copy: nothing moves); nearer a row's
    middle the drop goes into that folder, as before.
  - The insertion marker: a line 2 high, radius 1, in the accent, the rows' width
    (210), centred on the edge between two rows, over them (nothing moves).
  - Errors in the message row: "The favourites could not be saved.", "Favourites
    cannot be changed: the bookmarks file is too large" (over 64 KiB or 4096 lines:
    the defaults show and the file is never written), "Favourites cannot be changed:
    the bookmarks file is a link" (a link is never replaced by a file).

FILE DIALOG (PROPOSAL, owner 2026-12-17, docs/file-chooser-investigation.md; step C1
as built; logical px at 1x)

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

The window: 1500 x 1000, under Sash's server-side bar (owner: option A), so the designs'
window buttons are not drawn. DM Sans. Type: page and app names 34/600, section headings
21/600, app names in rows 17/600, reading text 17/400, everything small 13/400.
- Toolbar 55 high, padding 0 13, gap 8, a hairline below: the sidebar's toggle, back and
  forward (34 x 34, radius 8, white 8%, glyph 17), the search field in the middle, 420 x
  34, "Search apps and games". Typing opens a list 3 below the field: the popover
  surface, radius 13, padding 5, apps in rows of 55 (icon 34), words in rows of 34.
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
- What it can reach: rows at most 820 wide with switches, then what it asks for every time,
  and "Back to how it came". "Change" on the app page leads there (PROPOSAL).
- Installed: icon 44 in rows of 60; columns 130, 110, 140, 123; the row's menu 208 wide
  with rows of 34; "Shared parts that nothing uses any more" with Clean up.
- Updates: rows with icon 72 and what changed; Stop while they run; "Updated earlier" in
  rows of 60 with icon 34.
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
  PROPOSAL): a hairline above, 16 above and below, gap 13; the title 13/600, "When you are on
  Wi-Fi or a cable and the app is closed." 13 at 62%, the 42 x 25 switch. Off at first.
- An install that ends after the window was closed: a notification with the app's icon and
  name, "Installed and ready to open", and Open (PROPOSAL; the design only shows none).

TEXT EDITOR (owner, 2026-12-14, from the design 17 "Text editor (Markdown and
config)"; logical px at 1x)

- The window: 1500 x 960 (the compositor fits it to the output), the glass (as
  Settings: tint #15191C at 82%, blur 55, saturation 110%), radius 13 and the outline
  (sash-wm's). Superseded (owner, 2026-12-18): Sash's server-side bar as for Files
  (option A; the window buttons and the title on it, the title "<file> – Text
  Editor"); the editor draws no window buttons of its own and no minimize.
- The top row (the tabs and the tools, under Sash's bar), PROPOSAL (owner,
  2026-12-18): 47 high (was 55), padding 0 13 (was 0 13 0 3), as Files' tab row; gap
  5, a hairline (the hairline token) under it. (The window buttons that were here,
  three 34 x 34 slots with 15 px glyphs and 21 px hover squares, are removed.)
  - A tab: 34 high, radius 8, padding 0 13 (0 8 0 13 with the dot), gap 8, a file
    glyph 15 (stroke 1.8), the name 13/500; the current tab white 12% (the overlay
    at 12%) with the text token, the others no fill and secondary. Unsaved: an accent
    dot 8 (radius 4) in a 19 slot after the name; "Untitled" for a new text. Every
    tab keeps that slot (padding 0 8 0 13), so nothing moves when the close button
    shows. The close button (owner, 2026-12-15: shown while the pointer is over the
    tab; PROPOSAL values): in the slot, 19 x 19, radius 5, the close glyph 13 in the
    tab's text level, over the dot; the overlay at 12% and the text token while the
    pointer is on it. Closing another tab keeps the shown one; a tab with changes
    asks first. Ctrl+W and the menu close the shown tab. Many tabs (owner,
    2026-12-15: they scroll, as in a browser): the names are cut with an ellipsis, all
    to the same width, down to 34; below that the row scrolls by tabs, with an arrow
    at each end (21 x 34, radius 8, chevrons 15 at 62%, 45% when there is nothing
    more that way; PROPOSAL); the wheel over the row moves it a tab a notch, and
    Ctrl+Tab brings the tab it shows into view. (The 55 kept empty to move the
    window by is removed with the editor's own top row: Sash's bar moves it.)
  - The right buttons, 34 x 34, radius 8, 8 apart, glyph 17 (stroke 1.8): Find (a
    magnifier), the sidebar (a panel; X2) and the menu (three lines); the overlay at
    8% with a secondary glyph; on (Find open, the sidebar shown): the overlay at 12%,
    an inner ring white 14% and the text token. "+" (34 x 34, the overlay at 8%,
    glyph 17 at 62%) after the tabs opens a new tab.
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
  "Replace" (28 high, radius 6, the overlay at 8%, padding 0 10, 13 px at 62%).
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
- The type is DM Sans (owner, 2026-12-14), bundled beside Manrope (sash-text/fonts,
  OFL), at the sizes and weights above; its optical-size axis follows the size.
  Tabular figures are not applied yet (sash-text has no feature switch): known limit.
- Only notifications that arrived since the lock began, one card per app (at most 3,
  the newest apps first), "N new notification(s)" and the newest's time; the icon only
  by theme name, never a notification's own picture; no cards with Do not disturb.
- Same in both appearances (white text on the wallpaper).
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

LOGIN SCREEN (owner, 2026-12-16: "looks like the lock screen"; 2026-12-23: "it should
look identical, use the same widgets and stuff"; sash-greeter, for
Sash's own sash-dm). It is the chosen user's lock screen
(above): the same code draws both, and with one person and one session every pixel is the
same in both views (sash-shell/tests/login_like_lock.rs). Only what is listed here is its
own.

- What it is drawn from: the user's lock preset (the widgets in their places, the world
  clock's cities, the clock's place, the date or not), their picture as the lock screen
  draws it (blurred, a plain colour, or the file), the appearance and accent (the stand-in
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

- The arrow: a 13 glyph in a 21 square, radius 6, first in the capsule, 4 from its edge
  and 4 before the first icon (the capsule stays 116 with three icons). Closed: it points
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
- The menu: the dock menu (233 wide), 8 above the popup, centred on the icon; the app's
  rows, a line, "Show in the dock" or "Hide in the popup" (no pin glyph in the bundled
  set: its place stays empty, as for "Pin to dock").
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
- Glass "as the dock" with the mockup's own values: dark: tint #15191C at 62%, inner
  edge white 8%, top highlight white 10%, track white 8%, muted fill white 22%;
  light: tint #E8ECF1 at 62%, inner edge white 38%, top highlight white 55%, track
  white 34%, muted fill #12161A at 16%. Blur 55, saturation 135% (the compositor's
  blur has one saturation: 110%, as the dock). Shadow 0 1 2 black 20% + 0 21 55
  black 25% (not drawn: no surface has shadows yet).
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
  workspace) in its place, the client area under its bar, radius 3, cropped to the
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

QUICK SETTINGS CLOSE-UP (owner, 2026-12-15, mockup 11c; supersedes mockup 12's
quick settings where they differ). Panel 377 wide, padding 21, radius 21, as tall as
its content: 490 shut, each app row adds 34 (678 with five apps and Now playing).
Glass as the dock. Gaps: 8 inside a group, 13 between groups. Order: the six tiles
(two columns, 55 high, radius 13), 8, the Layout card, 13, the volume bar and its
arrow, [8, the app list], 8, brightness, 13, [Now playing, 13], the bottom row.
- Layout card: 55 high, radius 13, white 8%, padding 0 10 0 13, the glyph, "Layout"
  13/600, then the switch: a 34-high track, white 8%, radius 10, padding 3, 2 between
  segments; segments 28 high, radius 7, 10 either side of the word; the chosen one
  the accent with the on-accent text at 600, the other the secondary text at 500.
  Tiled is tile all, Floating float all, on this monitor (the default stays in
  Settings).
- Volume arrow: 34 square, radius 13, 8 from the bar; right while shut, down while
  open (open: the overlay at 12%; the mockup's 14% inner edge is not drawn, known).
- App list: one card, white 8%, radius 13, padding 5 above and below, 10 left, 13
  right; rows 34 high, 10 apart inside: icon 21 (a click mutes), name 13/500 in a
  fixed 96, a compact bar 21 high radius 8 (track as the indicator's, the accent to
  the level), the level right-aligned in 26. Muted: the name secondary, the fill the
  indicator's muted fill, a crossed speaker for the number. Newest first, at most six
  rows; more scroll inside (the wheel, or Previous and More apps under the rows).
  "System sounds" (the mockup's last row) is not shown: wpctl lists no such stream.
- Now playing: 55 high, radius 13, white 8%, padding 0 13 0 10; cover 34 (the
  player's icon without one), title 13/600 over artist 13 secondary, then previous
  17, play or pause 21, next 17, 10 apart. Only while something plays or is paused.
  The cover's corners: radius 8 (PROPOSAL, 2026-12-17: the radius rule, min(34 x
  0.236, 21) = 8; the mockup gives none). The player's icon is not cut. The lock
  screen's art keeps its own values (55, radius 13; the 1 x 1 widget 44, radius 13).
- Not built: the 160 ms list opening and the panel growing upward as one motion
  (the panel takes its new height at once).
- Brightness of several displays (owner, 2026-12-20), PROPOSAL: the bar is the
  brightness of the display whose dock opened the panel. With other displays whose
  brightness can change, an arrow follows the bar exactly as the volume's (34 square,
  radius 13, 8 from the bar, right while shut, down while open, the overlay at 12%
  open), named "Other displays' brightness". Open, 8 below it, the list in the app
  list's card (white 8%, radius 13, padding 5 above and below, 10 left and right),
  rows 34 high, 10 apart inside: the display's name 13/500 ("Display 2, 27 inch": its
  number and inches, never the monitor's own name) in a fixed 127 (the app list's
  icon, gap and name together, so the bars line up), the compact bar (21 high, radius
  8, the indicator's track, the accent to the level), the level right-aligned in 26;
  a display not read yet says "Reading…" (13 secondary) in the bar's place. At most
  six rows. No new colour, size or radius.
- Brightness writes (owner, 2026-12-20), PROPOSAL: a monitor driven over DDC/CI gets
  at most one write every 250 ms; the newest value wins and the last one is always
  written (the bar moves at once).

QUICK SETTINGS LISTS (mockup 50, owner, 2026-12-17; PROPOSAL where the mockup gives no
value; logical px at 1x)
- The Wi-Fi and Bluetooth tiles each have an arrow: the tile's last 34, as tall as the
  tile, a target of its own holding a 15 chevron (the tile's secondary text level); no
  outline at rest. A click on the tile switches it, a click on the arrow opens the
  list; the name and the state end 4 before the arrow (gap 10, margin -6) and shorten
  with three dots. An off tile keeps its arrow. Under the pointer the arrow takes
  sash-ui's hover (the overlay at 5% and a hairline) with radius 13 on all corners:
  the mockup's on-accent 12% with only the right corners rounded is not drawn (known).
- The page replaces the panel: 377 x 490 (padding 21, the content at least 448), the
  same glass; it grows upward for an open row and stops 21 below the top of the screen.
- Header 34 high, 10 apart: back 34 square, radius 13, white 8%, chevron 15; the title
  17/600; the switch 44 x 25 (sash-ui's toggle).
- 13 below, what is connected: an accent tile 55 high, radius 13, padding 0 13, gap 10:
  the glyph 21 and the name 13/600 in the on-accent text, the state 13 in the on-accent
  secondary ("Connected, secured", "Connected", "Connecting...", "Connected, battery
  80%"), and Disconnect: 28 high, radius 7, padding 0 10, 13/600 on-accent, its fill the
  on-accent token at 12%. Several connected devices: one tile each, 8 apart.
- A section: 13 above, its name 13/500 at the secondary level, 21 high, padding 0 5;
  then the list: white 8%, radius 13, padding 5; rows 34 high, radius 8, padding 0 8,
  gap 10: the glyph 21 (the text level), the name 13/500 (one line, three dots), at the
  end a 15 lock (the tertiary level) on a secured network, or a word at the secondary
  level ("Pair", "Could not connect", "Not supported"), or the busy glyph 15 and
  "Connecting" / "Pairing".
- Signal: three arcs; the ones a network lacks at 35% of the glyph's opacity (the
  mockup: white 30% next to 85%); one arc from any signal, two from 40%, three from 70%
  (as the status button).
- Wi-Fi: the connected tile, a Wired row in a list of its own while a cable is in (the
  cable glyph, "Wired", its state), "Known networks", "Other networks". Bluetooth: the
  connected tiles, "Your devices", "Nearby". Glyphs from the mockup: headphones
  (connected audio), earbuds (audio in the lists), keyboard, mouse, phone, a screen
  (display); a computer the Desktop symbol, anything else the Bluetooth symbol.
- The open row (a password, or a pairing's question): white 8%, radius 8, padding 0 8
  8; its name line 34 (the name 13/600), then the field 34 (sash-ui's compact field:
  white 8%, radius 8; the mockup's black 22% with a 1.5 accent line has no token, the
  focus ring shows focus), the eye 34 square beside it (glyph 17, secondary), 8, then
  Cancel (white 8%, 13/500) and the action (the accent, 13/600 on-accent; Connect,
  Pair, Confirm) 34 high, radius 8, 8 apart, sharing the width. A wrong password opens
  the row again with the placeholder "Wrong password, try again". A pairing asks
  "Does the device show 123456?" (Cancel, Confirm), or for the PIN or the code (a field,
  Cancel, Pair), or shows "Type 123456 on the device, then Enter" (Cancel).
- The bottom: "Network settings" / "Bluetooth settings", the All settings pill (34 high,
  radius 8, glyph 15, padding 0 13, gap 8) at the bottom of the 448, at least 13 below
  the lists. It opens Settings (there is no way yet to open it at a page).
- Switched off: one line at the secondary level in the lists' place ("Wi-Fi is off.",
  "Bluetooth is off.", or "... is off by a switch on the computer." with the switch
  unavailable). Nothing found yet: "Looking for networks..." / "Looking for devices...".
- Behaviour: opening the Wi-Fi page asks for a scan, the Bluetooth page starts a search
  (stopped on Back, on closing, or after 120 s); both are read again every 3 s while
  quick settings is open; rows keep the places they were first shown in while the page
  is open. A known network joins with one click; a new open network at once; a new
  secured one opens its row (Enter connects, Escape closes the row). A device of yours
  connects with one click and moves into an accent tile once connected; Pair pairs,
  trusts and connects. Back or Escape returns to the panel (the focus on the arrow); a
  second Escape closes it.
- Keyboard: each list is one tab stop, the arrows walk its rows (Tab walks the open row's
  field and buttons); the lower list shows what fits and scrolls one row at a time with
  the wheel, or with the arrow keys past its first or last row shown.

GALLERY (owner, 2026-12-15, from the mockup 25 "Photos app": Library, Viewer, Video,
Edit; the app is called Gallery; logical px at 1x)

The window: 1500 x 1000 under Sash's server-side bar (option A, as Software); the
mockup's top row stays inside as a toolbar without the window buttons. Window glass as
Files; at least 720 x 480 (PROPOSAL, as Software).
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
- Toolbar 55 high, padding 0 13, gap 8, a hairline below; buttons 34 high, radius 8,
  white 8% (the overlay at 8%), glyphs 17, labels 13/500; a toggle that is on: the
  overlay at 12% with a 1 px edge of white 14% (the outline token of a focused window).
Library
- The toolbar: the search field (the compact field) in the middle, 420 wide, "Search by
  date, folder or file name" (a name, a folder or a date: "november", "2025"). The
  thumbnail size: a pill 34 high, padding 0 10, gap 8, white 8%, a zoom-out glyph 17, a
  slider 76 wide, a zoom-in glyph 17; five sizes, row heights 89, 120, 150, 190 and 233
  (PROPOSAL; the mockup's rows are about 150, the middle size). Select (13/500,
  padding 0 13); while selecting, "Add N to Favourites" (the heart glyph) and Done
  (PROPOSAL: the one action on a selection).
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
- The toolbar: back (the arrow glyph), the name 13/600 over the time 13 secondary
  ("Today, 01:12", "Friday 30 October, 17:46"), padding-left 5; at the right
  Favourite (the heart; filled and on when it is one), Edit (the sliders glyph and
  "Edit", padding 0 13 0 10; a video cannot be edited) and Details (the pane glyph, a
  toggle, on at first). No share, delete or menu buttons (nothing behind them yet).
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
  the rows sit in sections, each only when something in it is known: a header 13/600
  tertiary (as the sidebar's "Folders"), 16 above it and 6 below (PROPOSAL), exposed as
  a heading; rows 34 with a hairline above each, the label 13 secondary at the left,
  the value 13 at the right (cut with an ellipsis). The sections and rows:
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
Video (owner, 2026-12-20, from the mockup 25's video view; the viewer's toolbar, strip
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
- The toolbar: Cancel (padding 0 13), "Edit" 13/600 over the name 13 secondary
  (padding-left 5); at the right Reset and "Save a copy": the accent fill, padding 0 16,
  13/600 in the text-on-accent token (the mockup's #0B1F1E); both unavailable while
  nothing is changed. Saving makes "<name> (edited).png" next to the original, then
  "(edited 2)" and on; never over a file (PNG: docs/plan.md "Gallery").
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
- The side pane 300, padding 21: "Crop" 13/600 tertiary, 13 below; the ratios Free,
  Original, 1:1, 3:2, 16:9: chips 29 high, radius 8, padding 0 9, 5 apart, 13/500
  secondary on the overlay at 8%, the chosen one the overlay at 12% with an edge of
  white 14% in the text token; 26 below. "Light": Exposure, Contrast, Highlights,
  Shadows; 10 below; "Colour": Saturation, Warmth. Each: the name 13 and the value 13
  secondary ("+12", "-24", "0") on a row, 10 below it the slider, 16 after it. At the
  bottom "Saving makes a copy next to the original." 13 secondary (two lines).
- The centred slider (sash-ui `Node::centred`): the track 3 high, radius 2, the
  overlay at 12%; the accent from the middle to the knob; a mark 1 x 9 in the secondary
  token at the middle; the knob 13, white. -100 to +100, a step a press.
SYSTEM MONITOR (owner, 2026-12-15, from the mockups 26 "System monitor (processes,
details, CPU, memory)", 27 "System monitor disks, network, graphics, startup" and 28
"System monitor menus, warnings, search and alerts"; logical px at 1x)

- The window: 1500 x 1000 when it opens, at least 720 x 480 (PROPOSAL, as Software);
  radius 13; glass as Software. Under Sash's own bar (option A): the mockup's 55 row
  without its window buttons is the toolbar inside the window.
- Colours (sash-theme's `monitor`): CPU teal #5EC4BE, memory purple #A78BFA, disks
  amber #E8B04B, network blue #6EA8FE, graphics green #7BD389 (the accent presets'
  swatches); danger pink #F2879B with text #3A0E18 (End task, Force quit, the
  warning's button); "Not responding" in amber; the warning's scrim #080A0C at 50%.
  light (PROPOSAL): CPU the light accent, memory #6D28D9, disks #7D4E00, network
  #0550AE, graphics #116329, danger #B42345 with white text, warning #7D4E00, scrim
  #080A0C at 30%. The mockup's 58% text is drawn at the tertiary token (as in the
  Text Editor).
- Toolbar: 55 high, padding 0 13, gap 8, a hairline below. The search field 420 x 34
  (radius 8, white 8%, the magnifier 15, 13 px, "Search processes") centred in the
  room left; the filter, a segmented control 34 high (white 8%, radius 8, padding
  0 3, gap 2; segments 28 high, radius 6, padding 0 10, 13/500 at the secondary
  token; the chosen one white 12% with a ring white 14% and the text token): All,
  Apps, Background; End task 34 high (radius 8, padding 0 13, gap 8, the danger hue
  at 14% with a ring of it at 30%, its text 13/600 in the danger hue, a cross 17);
  the details pane's button 34 x 34 (white 8%, radius 8, glyph 17).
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
  and Force quit (flex, 34 high, radius 8, gap 8, 13/600: white 8%, and the danger
  fill) 21 above the charts; two chart cards (flex, gap 8, radius 8, white 8%,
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
  (13 tertiary, padding 8 21 10, a hairline on top). A minute of readings fills the
  width; fewer are drawn from the right edge, one step per second (PROPOSAL).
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
- Startup apps: a card (radius 13, raised, padding 8 21 5): a head 34 ("App" and
  "Opens at login", 13 secondary) and rows 55 with a hairline on top: the icon 34
  (gap 13), the name 13/600 over "Set by the app" or "Added by you" (13 secondary),
  the switch 44 x 25 at the right.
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
- The warning before ending something the desktop needs: the scrim over the window,
  a card 440 wide 190 from the top (padding 26, radius 21, the raised token, a ring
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

- The window: Basic 377 x 518, Scientific 610 x 518 (its grid 220 and a gap 13 more),
  the History pane 233 more; at least 377 x 518; radius 13; glass as Software. Under
  Sash's own bar (option A): the mockup's 55 row without its window buttons is the
  first row inside the window. A floating window takes its mode's width when the mode
  or the pane changes (PROPOSAL); a tiled, snapped or maximized one keeps its size and
  the keypad's columns flex (Flex 220 : 335).
- Type: DM Sans throughout.
- The top row: 55 high, padding 0 13. The mode menu centred: 34 high, radius 8,
  padding 0 8 0 12, gap 5, 13/600, a chevron 15 (stroke 2) at the secondary token. The
  History button 34 x 34, radius 8, the glyph 17 (stroke 1.8) at the secondary token;
  open: white 12% (the mockup's 13%) with a ring white 14% and the glyph at the text
  token. Convert has no History button.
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
  Earlier (13/600 at the tertiary token, the mockup's 58%; padding 8 8 2); entries
  padding 8, radius 8, right aligned: the sum 13 at the secondary token and the result
  17/600 2 below; groups 13 apart. "No sums yet" (13, tertiary) when empty. A window
  narrower than its mode and the pane together (a tile) shows the pane alone under the
  top row, full width (PROPOSAL); Page Up and Page Down move the list by five entries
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

- The window: opens at 1500 x 1000, at least 420 x 300 (PROPOSAL), radius 13, glass as
  Software. Under Sash's own bar (option A): the design's 55 row without its window
  buttons is the first row inside the window. Type: DM Sans throughout.
- Calendar colours, the same in both appearances: Teal #5EC4BE, Blue #6EA8FE, Violet
  #A78BFA, Rose #F2879B, Orange #F0965A, Amber #E8B04B, Green #7BD389, Grey #AEB6BE. The
  design has eight swatches; Orange and Grey are a PROPOSAL. Text and ticks on a full
  colour: #15191C.
- An event's box: its colour at 42% on the page, once it is over 22%; the name in white
  tinted 30% with the colour, the time and place white 80%. Light (PROPOSAL): 30% and
  15%, the name #12161A tinted 30%, the rest #12161A at 80%, a calendar's line or name on
  the page #12161A tinted 45%. The event chosen: the full colour.
- The top row: 55 high, padding 0 13: the sidebar's toggle, New event (34 high, the
  accent, 13/600), the views (Day, Week, Month, Schedule) as segments in the middle, the
  search 190 x 34. Under 760 wide the search is a button, under 560 New event is its
  glyph and under 500 the views are a dropdown (PROPOSAL).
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
  gap), from the top-left of the usable area: the dock's zone (13 + 97) taken off the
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
  buttons. No slide-in (PROPOSAL: no motion yet) and no shadow.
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
- The indicator: while sash-wm serves any capture session, a button before the status
  button in the dock's right zone, the status button's size (55, radius 13), filled
  with the danger colour at 16% (the destructive button's fill) with the desktop glyph
  (21) in the danger text token (PROPOSAL); named "Screen sharing: show what is
  shared". It follows sash-wm's own count; no animation. While sharing the dock stays
  shown, also with `dock.autohide` on (owner, 2026-12-17), except over a fullscreen
  window.
- Its menu (the dock's menu style, above it): the header "Sharing your screen", then
  "Stop sharing with «app id»" per cast ("Stop sharing with an app" when the app has no
  id); with no cast the shell knows of, one "Stop sharing" row that stops every
  capture.

DOCK APP MENU (mockup 52 "Dock right-click menu on an app, version 2 with window
previews", owner, 2026-12-18; logical px at 1x; PROPOSAL where marked)
- The panel: the launcher's power menu's (padding 5, radius 13, the popover token with a
  1 px inner line at white 10%), 233 wide whatever the titles. Rows as the power menu's:
  34 high, radius 8, padding 0 10, glyph 17 (the chrome set; a row with no glyph keeps
  its empty 17 place), gap 10, label 13/500; the row under the pointer fill 8%; the
  keyboard's focus the 2 px accent ring. The line 1 px white 10%, 5 above and below, 8
  in from the sides.
- The section name "Windows": 21 high, padding 0 10, 13/500 in the labels colour.
- A window row: 65 high, radius 8; 5 in, the preview 89 x 55 (radius 5, the preview
  backdrop under it, a 1 px line in the preview edge colour around it), 10, the title
  13/500 on at most two lines of 17 (then three dots), under it the status 13/400 in
  the labels colour ("In front", "Minimized", else "Workspace N"), 10 before the edge
  (the text 109 wide). The picture is the window's live picture drawn by sash-wm,
  fitted into the preview keeping its shape and centred; a minimized window shows its
  last picture at 50% and its title in the secondary token.
- The close chip on the row under the pointer (or the row with the keyboard's focus):
  21 square, radius 6, the close chip colour with a 1 px inner line in the preview edge
  colour, the close glyph 13 in the text token, 3 in from the preview's top right
  corner.
- Colours: dark: labels white 72%, preview backdrop white 6%, preview edge white 14%,
  close chip #15191C at 86% (the mockup's). PROPOSAL, light: labels #1B2126 at 72%,
  preview backdrop #1B2126 at 6%, preview edge #1B2126 at 14%, close chip white 86%.
- Glyphs: New window plus, Open app-window, Show all windows copy, Add to desktop the
  desktop glyph, Move left and right (up and down) the arrows, Close the close glyph; an
  app's own action its Icon from the theme. Pin and Unpin and Move to workspace have no
  glyph in the chrome set (empty place, PROPOSAL).
- Order: New window (Open when not running; none for Settings once open; an action
  named "new-window" takes its place), the app's own actions from its desktop file (at
  most 8), then from two windows up a line, "Windows", a row per window (the newest
  first, at most 4), Show all windows ("Show all N windows" past 4); a line; Pin to dock
  or Unpin from dock, Add to desktop (desktop items on), Move left and Move right (up
  and down on a side dock), Move to workspace N (one window), Move to display N (one
  window, PROPOSAL below), Close window or Close all windows. A window's own tile (minimized, or no known app): the app's rows, a line,
  Restore (Show window when not minimized), the pin, Add to desktop and workspace
  rows (kept from the earlier menu), Close window.
- Move to display N (owner, 2026-12-20; changes mockup 52; PROPOSAL): only with two or
  more displays, for one window (an app with one window, or a window's own tile), a row
  "Move to display N" for every display but the window's own, by number (connector
  order, as Settings and Identify), right after the workspace rows; no glyph (as Move
  to workspace). It moves the window to that display's shown workspace.
- Force quit (owner, 2026-12-22; changes mockup 52; PROPOSAL): the last row, after Close
  window or Close all windows, while the app has a window; no glyph; the label in the
  danger token. The first press changes the label to "Quit and lose changes?" and the menu
  stays; a press at least 377 ms later (so not a double click) ends the app; Esc or a
  press outside cancels.
- Keys: Up and Down move, Enter chooses, Delete closes the window on the row with the
  focus, Esc closes the menu. A choice, a press outside or Esc closes it.

APPS AT SMALL WINDOW SIZES (owner, 2026-12-19; logical px at 1x; all PROPOSAL)
- Scrolling (PROPOSAL, 2026-12-23): a wheel notch goes 55 at the normal scroll speed, in
  every Sash app; a touchpad goes its own distance. A list that moves by whole rows (the
  launcher, long menus, quick settings' lists, the Calculator's history, the Text
  Editor's sidebar and tabs) goes one row a notch. Both follow the scroll speed setting;
  the volume and brightness indicator stays at one step a notch at most.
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
  first in the toolbar (Settings: at 13, 13 from the window's corner, 34 + 8 left of
  the search field while docked, a 47 px band above the page card while hidden; Text
  Editor: where it was). Shortcut Ctrl+B. Settings' page column keeps an 8 px margin on
  its left while the sidebar is not docked.
- The narrowest page beside the docked sidebar: 377 (Software, Files, the file dialog,
  Gallery, System monitor, Text Editor: collapses under 233 + 1 + 377 = 611); Settings
  472 (collapses under 705).
- The sidebar over the page: its own width (233) and a 1 px hairline on its right edge,
  the popover surface, full height under the toolbar, no scrim.
- Minimum window sizes: Settings 480 x 300, Software 425 x 300, Files 506 x 340, the
  file dialog 548 x 340, Gallery 440 x 300, System monitor 564 x 300, Text Editor
  420 x 300, Calculator 300 x 300 (opens at 377 x 518), Calendar 420 x 300. Each is the toolbar's fixed
  controls with a search or path field of 144 (the menus' minimum width), except
  Settings (every row keeps a readable label), Text Editor (the find bar) and
  Calculator (the keypad's four columns).
- Files' list beside the details pane keeps names at least 144 wide (else the pane
  waits). Gallery's viewer stage keeps at least 415 (21 + 150 + 13 + 55 + 13 + 150 + 13):
  the details pane is left out under 716. The file dialog's Save footer goes to two rows
  under 700. The Text Editor's find and replace fields narrow to 89 at the least (the
  rest of the find row with its padding: 300).

NOTIFICATIONS (mockup 58) (2026-12-20; the owner's mockup 58 "Notifications every kind,
with dimensions"; docs/notifications-redesign-investigation.md; logical px at 1x)

Accepted by the owner (2026-12-20). It is taken from the mockup unless it says
otherwise, and supersedes the B4 and B4b PROPOSALS (PANELS) where they differ. The
mockup is dark only: every light value is still a PROPOSAL. Font DM Sans (as the
mockup, the lock screen and the screenshot tool).

- Colours in one line (the tests read it): dark: soft shadow black 25%, contact shadow
  black 20%, outer line black 8%, inner line white 8%, top highlight white 10%, picture
  ring white 14%, reply field black 22%, progress track white 12%, screen pile #15191C at
  48% and #15191C at 34%, list pile white 6% and white 4%, menu line white 10%, menu
  shadows black 45% and black 25%; (the light values are a PROPOSAL) light: soft
  shadow black 14%, contact
  shadow black 10%, outer line black 8%, inner line white 38%, top highlight white 55%,
  picture ring black 10%, reply field white 46%, progress track white 46%, screen pile
  #E8ECF1 at 48% and #E8ECF1 at 34%, list pile black 4% and black 3%, menu line black 8%,
  menu shadows black 22% and black 12%.
- The surface: each toast is its own top-layer surface, the card inside its shadow
  (55 to the left, 21 above, 76 below, 21 to the right, the right margin itself); only
  the card (and an open More menu) takes the pointer (an input region).

- The toast (every kind keeps this frame):
  - Shape: 377 wide, padding 13, radius 21.
  - Glass: the glass tint (#15191C at 62%; light #E8ECF1 at 62%), the chosen blur
    (Medium 55), saturation 135%.
  - The edge, painted back to front:
    1. soft shadow 0 21 55 black 25%;
    2. contact shadow 0 1 2 black 20%;
    3. outer line: a 1 px ring just outside the shape, black 8%;
    4. the glass;
    5. inner line: a 1 px ring just inside, white 8% (light 38%, the osd's);
    6. top highlight: the shape less itself moved 1 px down, white 10% (light 55%).
  - Edge rules: shadows and the outer line only outside the shape (nothing under the
    glass); the shape snapped to whole pixels first; every line 1 px at 1x, growing with
    the scale, taking no layout room. Light shadows: 10% and 14% (the spec's light glass
    shadows).
- The content row: the app icon 34, 13, then the text column (304 wide; less 13 + 55
  with a picture).
  - A system notice (the shell's own) has a plate instead: 34, radius 8, white 8%, the
    glyph 21 at a 1.7 stroke, white 85% (light: the text token). A critical one's glyph
    is the danger colour (#F2879B, light #B4233F); urgency changes nothing else in the
    look.
  - Theme icons are drawn at 34 as given.
- Text: 13 everywhere, lines 18 (13 at 1.35; the mockup's 17.55 rounded, as the
  screenshot card).
  - The app line: the app name in the glassed secondary (white 72%; light #1B2126 at
    80%) at the left; the time in the glassed tertiary (white 55%; light the muted text)
    at the right, never wrapped, 8 apart.
  - The title 13 / 600, at most 2 lines.
  - The body in the glassed secondary, at most 3 lines; opened, at most 8; each cut
    with an ellipsis.
  - A pile's count line ("3 more from Telegram") in the glassed tertiary.
  - Times: "now" under a minute, "N min ago" under an hour, then the time of day
    past the hour.
- Heights: 26 + 18 x the lines (the app line counted), plus 13 + 34 with buttons.
- Buttons:
  - 13 under the text, 34 high, radius 8, 8 apart, sharing the width, the overlay's 8%,
    13 / 500, in the app's order.
  - An inline-reply action is the accent with the on-accent text at 13 / 600.
  - More than three: the third is "More" with a chevron 13 at a 2 stroke, 5 after its
    label. It opens a menu 178 wide, its right 13 in from the toast's right, 5 under the
    button: the popover token, radius 13, padding 5, an inner line white 10%, no outer
    line, shadow 0 1 2 black 25% + 0 13 34 black 45%; rows 34, radius 8, padding 0 10,
    13 / 500, the row under the pointer 8%.
- Close and Show all:
  - 21 square, radius 6, the overlay's 12%, glyph 13 at a 2 stroke, white 85% (close;
    chevron down to open, up to shut); 10 from the top and the right, 5 apart, in the
    time's place.
  - Close always shown, the time moving left of it (8 apart); Show all only when the
    text is cut (owner, 2026-12-20). A click on the card elsewhere is the default action,
    as is the Open button.
- Reply: the field takes the buttons' place.
  - The field: 34 high, radius 8, fill black 22% (light: white 46%, PROPOSAL), an inset
    line of 1.5 in the accent, padding 0 10, text 13 in the text token.
  - 8 to Send: 34 square, radius 8, the accent, an arrow-up glyph 17 at a 2 stroke in
    the on-accent text.
  - Enter sends and closes the toast; Esc brings the buttons back.
- A picture (image-data; image-path is refused): 55 square, radius 8, cover-fit,
  13 from the text at the top right; a 1 px ring outside it of white 14% (light black
  10%, PROPOSAL). The app icon stays.
- Progress (`value` 0 to 100):
  - Under the title, a row 21 high, gap 8: the track 5 high, radius 3, white 12% (light:
    the light glass's strong fill), the fill the accent.
  - Cancel (an action keyed `cancel`) 21 square, radius 6, the overlay's 8%, the close
    glyph 13.
  - Under it the body on one line in the glassed secondary (tabular figures when
    sash-text has them). No countdown while a value is given.
- The screenshot card: as "SCREENSHOT TOOL (mockup 56)" (the mockup draws its picture
  111 x 89; that section's 55 to 144 wide holds).
- Now playing (owner decision 15):
  - One row, centred, gap 13, 81 high.
  - The cover 55, radius 8, the picture ring. No cover: a plate 55, radius 8, white 8%,
    a music-note glyph 21 at a 1.7 stroke, white 85%.
  - The names (168 wide with three controls): title 13 / 600, artist glassed secondary,
    player glassed tertiary, each on one line with an ellipsis.
  - The controls 34 square, side by side, bare (under the pointer white 8%, radius 8):
    previous and next glyphs 17, pause and play 21, stroke 1.8, white 96%. A player that
    cannot skip shows play or pause only.
- A pile (several from one app on the screen): two glass edges under the toast. The
  first is 13 in from each side, 8 lower, the tint at 48%. The second is 26 in, 16
  lower, the tint at 34%. Both radius 21, the same blur, the inner line only, no
  shadows. The slot is 16 taller.
- The Do not disturb summary: the plate with the moon glyph, the app line "Do not
  disturb", "N notifications came in", "From A, B and C." (more than three: "From A, B
  and N others"), and the button "Show them".
- On the screen:
  - The main display's usable area, top right: 21 from the top and the right, 13
    between toasts, the newest on top, three at most (a pile counts once); a fourth
    sends the oldest to the list.
  - The top layer; a critical toast on the overlay layer while a full-screen window
    shows.
  - The others slide down when one comes: 233 ms on the design's curve (the Motion
    ramp; decided 2026-12-20).
- The list (the calendar popover, 377 wide, padding 21, the glass):
  - The header: 34 high, 8 into the padding. "Notifications" 17 / 600, 8 to "N new" 13
    in the glassed tertiary on the same baseline. "Clear all" is a bare text button, 13,
    glassed secondary.
  - A card: radius 13, the overlay's 8%, padding 10 13 10 10, gap 10, the icon 34 or the
    plate. The title 13 / 600 on one line, with the time of day in the glassed tertiary
    at the right. The body in the glassed secondary, at most 2 lines. The app's name in
    the glassed tertiary. A picture 34 square, radius 8, its ring, at the right. Cards
    5 apart.
  - Under the pointer the time gives way to Clear (21 square, 8 from the top and the
    right, the overlay's 12%, the close glyph 13); same decision as Close above.
  - A pile: two edges under the card, 8 and 16 in from the sides, 5 lower each, 34 high,
    radius 13, white 6% and 4% (light: black 4% and 3%, PROPOSAL).
  - An opened group: a line 34 high, padding 0 8 0 10, gap 8: the app's name 13 / 600,
    "Show less" (a bare text button, glassed secondary), Clear for the app (21 square).
    Then its cards without the app line, 13 under the group.
  - Order: critical first, then the newest. Empty: "No notifications" in the glassed
    secondary where the cards would be. It scrolls inside the popover (replacing
    the 3 to a page): at most 377 high, then it scrolls (PROPOSAL, 2026-12-20).
- As built (2026-12-20), where it differs: the picture sits below the app line (so Close
  never covers it); a pile's edges on the screen get no blur of their own (one blur
  region per surface) and are drawn only where the card does not cover them; the list's
  Clear is always shown (left of the time's place) and a pile opens by its "N more" text
  button; the Now playing toast has no Close and, with no cover, shows the player's
  icon (else the play glyph: there is no music-note glyph in the set) on the plate; the
  Now playing names are DM Sans 13 like the rest of the toast.

ACCOUNT MENU (mockup 61) (owner, 2026-12-22; "Launcher: the menu on your name, with
dimensions")

- Your name in the launcher's footer is a button: 34 high, radius 17, the avatar 34, 13,
  the name (body text), 13. No fill at rest, the toolkit's hover, the overlay at 12% while
  its menu is open. The name is cut past 233 (PROPOSAL).
- The menu is the power menu's box (208 wide, padding 5, radius 13, the popover token, the
  hairline), its left edge in line with the name's, 8 above it.
- First row 55 high: avatar 34, 10, the full name 13/600, "Account settings" in the menu's
  label colour. Rows 34 high as in the power menu, "Super+L" at the right of Lock. Lines as
  there. "Switch to" is a section label (21 high); a person's row has an avatar of 21 in the
  glyph's place and a note at the right: "logged in", or "log out first" on a disabled row.
  At most 8 people (PROPOSAL). Avatars without a picture: initials on the accent at 20%.
- The log out question: the scrim; a card 440 wide, padding 26, radius 21, the popover
  token, an edge of the menu's edge token; the title in the title style, 8, the line in
  secondary text, 21; a list of radius 13 on the raised surface with a hairline, rows 55
  high (icon 34, 13, the app's name over its window's title, 16 at the sides), five rows at
  most, the last counting the rest (PROPOSAL); 26; Cancel and "Log out anyway" 34 high,
  radius 8, 10 apart, at the right, the second the danger colour on itself at 16%.
- Apps have 3 s to close before the question (PROPOSAL). The light values are PROPOSAL.

EMOJI PICKER (mockup 68) (owner, 2026-12-22; "Emoji picker: in place, states, how it works,
with dimensions")

- 377 x 404, radius 21, padding 13. Glass: the page tone at 80% (dark #15191C) over blur 55
  at saturation 135%; the edge white 14%. DM Sans. No shadows, as the other popovers. The
  light values are PROPOSAL.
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
