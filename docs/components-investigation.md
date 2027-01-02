# Shared components: what we have, and what the boards want

Step 0, 2026-12-26, and the owner's answers the same day (section 3). Sections 1 and 2 are the
comparison as it was before step 1; the code in them is main at 51fda65. The boards are in [docs/components](components/README.md).

The owner spoke of a README with the rules, the sizes, the build order and a picture of each
part. It was not in what was sent, so this follows the seven boards; board 75 has the labels,
the order and the six rules. The owner was told and answered "just do what it says in the
components", so the boards are the source. Should the README come later, it wins, and what is
built has to be checked against it.

All sizes are logical pixels. "r" is a corner radius. "PROPOSAL" means a value nobody has
approved yet.

In short:

- Every colour on the boards is already a token in sash-theme, with the same value.
- Of 46 parts, 22 are in sash-ui, 3 are partly there, 20 are not, and one (the notification)
  is the shell's. Many of those in sash-ui lack one or more of the five states.
- Every app still draws something of its own. Settings, Files, Calendar and the shell draw
  the most.
- 45 questions need the owner's answer. Eleven of them decide how the desktop looks.

## 1. Every part

Shared by many rows, so said once here:

- **Hover** fades in 144 ms (`sash-ui/src/ui.rs`, `fades`). **Pressed** jumps, and the thing
  also shrinks by 1; the boards show no shrinking. **The ring** is 2 wide and 3 away, for the
  keyboard only, and glides to the next thing.
- **Disabled**: the boards take the fill away, draw a 1 px outline and use secondary text.
  sash-ui does that for the switch alone. A container (so every `add_button`) keeps its fill.
- **Screen reader**: a part with "role" below has the right one. sash-ui has no role for a
  table, a tree, a tooltip, a progress bar, a date grid or a number field.
- **Window**: most of an app is drawn in its own surface. Files, Calculator and System
  monitor put menus on popup surfaces, which may reach outside the window.

### Controls (board 71)

| Part | Now | Apps with their own | What differs from the board |
| --- | --- | --- | --- |
| Button | `controls.rs` `add_button`, `Tone`. The older `tree.rs` `Node::button` is a second one | `Node::button` in Settings (about 46 places, tests among them), System monitor, Text Editor, the file dialog, consent, authenticate, cast picker, keyring, lock screen and login screen. Drawn by hand: Software `parts.rs button`, System monitor's pane buttons, `logout.rs`, quick settings' `half_button`, the launcher's `footer_button`, a toast's `button` (28 high), the screenshot card | Size, corner and colours match. Missing: a glyph (13 at that side), the disabled look. `Node::button` has 13 at the sides, 13/400 text and no fill |
| Quiet button | Not there; `Node::button` is nearest | Files' bar, Calendar `bare_square`, clock panel `quiet_button`, launcher `button`, a toast's second button | A new tone: the button's size with no fill until pointed at |
| Icon button | `Node::icon_button` | Nearly every app: file dialog `tool_button`, Gallery `icon_button`, Calendar `square`, Text Editor (28, r6), Settings `more_button`, Software `round_arrow`, Terminal's search box, the shell | Glyph 21, board 17. No tooltip. Apps give it a standing 8% fill, the board none; Gallery and the file dialog mark the chosen one with a ring too |
| Button with a menu | Not there | Files `ask.rs` (the archive's kind), Calendar `word` | New: the arrow, the split one, the working one with a ring |
| Switch | `Node::toggle` | None | Size matches. The knob jumps. No look when pointed at or pressed. Role is right |
| Checkbox | `add_checkbox` | Calendar `tick_box` (in the calendar's colour) | Matches. Missing: the line for "some of them", hover, pressed, disabled |
| Radio button | Not there | Settings `appearance.rs radio_line` | 17 is right. A tick 11 where the board has a hole; label 8 away, board 10; no second line; the unchosen ring is tertiary, board muted |
| Segmented control | `add_segmented` | `window_bar.rs` `Choice` (28, in the bar), quick settings `layout_row`, System monitor's priority, screenshot tool (r10 and 7) | Matches. No disabled look; the choice jumps |
| Slider | `Node::slider`, `add_slider_value`, `add_slider_words` | Gallery's edit pane and seek bar place it themselves | Track, knob and value match. The one with a middle has a track of 3 and a knob of 13; the board keeps 5 and 17 |
| Level bar | `level_bar`, `compact_bar` | None | Matches; glyph size is set by the caller |

### Fields (board 72)

| Part | Now | Apps with their own | What differs from the board |
| --- | --- | --- | --- |
| Text field | `Node::text_field().small()` | Files `ask.rs field_box` (39 high) and the rename field (28, r6, ring 2); a toast's reply; quick settings' password field | Size matches. A mouse click shows only the caret, no ring. No disabled look |
| Field with a label | Not there | Files `ask.rs` (error line under it), Calendar `form_row` (label at the left, 89 wide), Settings and the shell's dialogs | New: label above, help or error below, the red ring, checked on leaving |
| Search field | `text_field`, small and big; `window_bar.rs` `Field` in the bar | Terminal `build_search` (118 wide in a box of 44), Text Editor's find row, the launcher's search line | Small and big match. The clear cross is only in the bar's one |
| Password field | `add_password` | Files `password_field` (eye in 29 x 29, glyph 17), quick settings (28, 17), authenticate, keyring, lock screen | Eye 15 matches. Nothing says Caps Lock is on |
| Text area | Not there | None; the Text Editor's page is not a field | New |
| Number field | Not there | `window_bar.rs` `Entry::Stepper` in a menu, Terminal's font size through it | New |
| Dropdown | `add_dropdown` | Calendar `frame.rs dropdown`, Files' kind button | Matches. No disabled look |
| Dropdown, open | `controls.rs add_menu` | Calendar `build_list` (300 high, 12% fill for the chosen, no tick), Calculator's unit menu, quick settings' outputs | Matches: 5 below, 6 rows, tick, search. Second-line rows are 48. It scrolls by whole rows and draws its own bar |
| Date and time | Not there | Calendar `build_picker` and `month_grid` (cells 29, today filled), the clock panel's month, Settings' `datetime.rs` lists | New. Days 34. Weeks start on Monday everywhere now |
| Colour choice | Not there | Settings accent (29 in 37) and lock screen `swatch_row`, Calendar `color_choice` (29 square, r8, a tick) | 25 round, 13 apart, a ring of 2, the name in a tooltip |
| Shortcut | `add_keycap`, `add_capture` | No app uses them; Settings' shortcut list is text | Matches |
| Code | `add_code` | None | Matches. For reading only; the board also types into it |

### Lists and pages (board 73)

| Part | Now | Apps with their own | What differs from the board |
| --- | --- | --- | --- |
| Window bar | `window_bar.rs`, built after b435bed | None (the file dialog has the ordinary bar) | Done. Settings has no three dots |
| Page frame | Not there | Files `view.rs Page` (r13), Settings (r10, margin 8), Software, Gallery, Text Editor, System monitor and Calendar their own | One shape: the round corner only where bar and list meet, a line, no margin |
| Rows | Not there | Settings `rows.rs` (`row_node`, `switch`, `picker`, `sub_row`) and its pages; System monitor `startup_page`; Software `auto_update_row`, `update_row`; Gallery `detail_row`; Files `props.rs`; the consent and log out dialogs | Settings: 55 high in a grey card with 16 at the sides, content up to 780. Board: 47 or 55, no card, up to 620. Only the control reacts to a click |
| Section heading | Not there | Settings `section`; Software `heading`; Gallery `detail_section`; System monitor `side_header`; Calculator `group_head`; the menus' `section` | 13/600 and 21 above match. The board has a set height of 34 and one action at the end |
| List row | `Node::list_row` | Settings search results (48), Software `app_row` (81) and installed rows (60), Calendar's search and calendars (60, 66), launcher `row`, quick settings `list_row` (39) | 55 is right; few apps use it. No picture or value of its own |
| Table | Not there | Files list, file dialog, System monitor (heading 62), Software `installed_table`, Settings' Disk Map list (39) | Rows 34 match in Files and System monitor. System monitor cannot turn the sort around; Software cannot sort |
| Sidebar | `sidebar.rs`, only when it hides | Settings `build_sidebar` (glyph 15), Files `side_row` (19), Software, Gallery, System monitor (17), Text Editor (29 high), Calendar, the file dialog | 233, rows 34 and Ctrl+B match. Glyphs are 15, 17 or 19; values and headings have three greys |
| Tree | Not there | Text Editor (rows 29, 16 per level), System monitor `child_row` (31) | New: 34 and 21. Left and Right work in the Text Editor |
| Tabs | `window_bar.rs` tabs, in the bar | Files `tabs.rs` (a row of 38) | Two of them. Files: 121 at least, then the row scrolls, tabs can be dragged. The bar: 89 at least, then the rest goes in the menu |
| Path | `window_bar.rs` crumbs, with typing | File dialog's crumbs, Disk Map `map_path_row` (34) | Matches, except that parents go from the start, not the middle |
| Tile | `Node::tile` | Files' cells, Software `tile`, launcher, desktop items, Gallery's thumbnails | r13 and 13/500 match in most |
| Avatar | Not there | Settings `users.rs`, `menu.rs avatar`, launcher, lock and login screens | Sizes 21, 29, 34, 55; fill accent at 20%, board the accent tile. Lock screen has a gradient of its own |
| Scroll bar | `ui.rs scroll_bar` | `controls.rs add_menu`, Files, Text Editor and Terminal grids | 3 and 5 match. It is always there while something is out of view, does not widen and cannot be dragged. Rows do not keep 13 free |

### Menus and messages (board 74)

| Part | Now | Apps with their own | What differs from the board |
| --- | --- | --- | --- |
| Menu | `window_bar.rs add_menu` (glyph, keys, red, greyed, ticks), only under the bar | Files `menus.rs` (the fullest: submenus, typing to a row), shell `menu.rs` and `menu/dock.rs` (on glass), Disk Map, Software `build_menu`, Calendar `build_menu`, System monitor (padding 8), a toast's More, screenshot tool, Calculator | All near 233, 34, 17, 5 and 13. Submenus only in Files and the dock; typing to a row only in Files |
| Tooltip | Not there | Tray `label`, Terminal `build_tip`, emoji label | New. Files, Settings and the rest show no name at all for an icon |
| Popover | Not there | Calendar's cards (r21, padding 21), System monitor `build_add`, quick settings (a panel, not this) | New: r13, padding 13, 8 away |
| Dialog, asking | `add_dialog`, `add_dialog_buttons` | Files `ask.rs` (377), Terminal `build_question` (377), Text Editor `build_ask` (r13, title 15/600, no dimming), System monitor `build_warning` (solid red button), Calendar `build_which`, `logout.rs` (440), consent, authenticate, cast picker, keyring (377) | 440, 21, 26, 10 match. Buttons are exactly 96, board at least 96, so longer words have no more room. No shadow. The bar is not dimmed |
| Dialog, with fields | `add_dialog` with a body | The same, and Calendar's form | 13 between fields matches. Whether Enter does the accent button in each is to be checked in its step |
| Message at the bottom | Not there | Files `pill.rs`, Terminal `build_pill`, Calendar `build_note` (47 high, r13, 21 up, 8 s); Undo rows on five Settings pages | Files has the board's one |
| Banner | Not there | File dialog's and System monitor's notices (`startup_notice`), Settings' `note_row` | New |
| Progress | Not there | Files, a toast, clock panel, Software `bar` and `pill`, Settings `storage.rs`, lock screen | Bars are 5 high with r3 or r2.5. No spinning ring but the Terminal's tab and quick settings' "busy" |
| Empty page | Not there | Files `build_empty` (glyph 44), Gallery `build_trouble` (34), System monitor `build_no_match` (tile 55, title 21), Calendar `empty` (one line), Text Editor, Terminal | Glyph 34, title 17/600, one button |
| Count | `Tile` badge in the dock | Settings' search count, Files' drag badge (21) | 19 high, board 17 |
| Notification | `notifications/banner.rs` | None | See question 27 |

### Already right

Colours; the type sizes in `TextStyle`; the curve and the times 144 and 233; wheel gliding
(`scroll.rs`); the window bar; the path; sidebar hiding; DM Sans.

## 2. Colours, sizes and corners written in the apps

Colours: almost none. Sizes and corners: every app. Each also has its own copy of
`WINDOW_RADIUS` 13, a radius of 8, and small helpers for a line, a gap and a padding.

| App | Colours | Corners | Text sizes of its own | Sizes worth a look |
| --- | --- | --- | --- | --- |
| Settings | none | 1.5, 2.5, 3, 5, 6, 8, 9, 10, 11, 13 | 17/600 | row 55, result 48, map row 39, swatch 29, content 780 |
| Files | none | 4, 6, 8, 10.5, 13, 21, 22 | 15/600 | field 39, dialog 377, fact rows 39 and 44, glyphs 13 to 44 |
| File dialog | none | 8, 13 | none | columns 90 and 170 |
| Software | two whites on a brand colour; brand colours come from the catalogue | 3, 5, 8, 13, 17, 21, 22 | 55/600 | app row 81, table row 60, menu 208 |
| Text Editor | none (swatches show the text's own) | 2, 3, 4, 6, 8, 13 | 13/500, 13/600, 15/600 | row 29, find row 44, button 28 |
| Gallery | none | 3, 5, 6, 8, 21 | 21/500 | round button 44, chip 21, thumbnails |
| System monitor | none | 3, 5, 6, 8, 10, 13, 21 | none | heading 62, popover 377, menu padding 8 |
| Calculator | none | 7, 8, 13 | its display: 11 to 55 | key 55, chip 28, menu 196 |
| Calendar | none (event colours are in the theme) | 1, 2.5, 3, 5, 6, 8, 13, 14.5 | 12/600 | cells 29, rows 60 and 66, list 300 |
| Terminal | the 256 colours programs ask for | 8, 13, 21 | none | box 44, field 118, card 377 |
| Shell, lock and login screen | none | 1, 3, 4, 5, 6, 7, 8, 10, 13, 15, 17, 20, 21, 26, 34 | 12 to 144 | about 480 number constants of every kind; the panels' are from the owner's designs 76 to 81 |

Some of these belong to one picture (a calculator's key, a battery) and are not a shared
part. Question 45 asks where such a value may live.

## 3. The questions, and the owner's answer

The owner, 2026-12-26: **"just do what it says in the components"**. So the boards decide every
question below, with two rules for what they leave open: where two boards disagree, the board
about that part wins over the general one; where they say nothing, what is there today stays.
What that gives, question by question ("later" names the step of section 4 that builds it):

| Question | What is built |
|---|---|
| 1 Grey boxes | None. Rows stand on the page with a line between. Done in step 1. |
| 2 Page width | 620 at most. The Disk Map and the lock screen's editor cannot fit and are exceptions; the theme cards fit. Silent on left or centred: centred, as today. Done in step 1. |
| 3 Page frame | The page touches the bar and the edge, round (13) only at the top left. Step 5, all apps at once. |
| 4 Sidebar | Hides under 900; under 560 one part at a time. Step 5. |
| 5 Scroll bar | Gone a second after the last scroll. Step 9. |
| 6 Dimming the bar | The dialog dims the bar too. It needs a change in sash-wm; whether the window can still be moved and closed then is not on the board, so it can. Step 4. |
| 7 Dialog width | 440, 26 inside, title 21, for all. Step 4. |
| 8 Tabs with no room | 121 at least, then the row scrolls. Step 6. |
| 9 A clicked field | Gets its ring, on its edge (board 72, about fields, over board 70). Step 8. |
| 10 Today | Accent text, the chosen day filled. Step 8. |
| 11 Corners | The five (5, 8, 13, 21, 26) replace the 0.236 rule. Each part as its step comes. |
| 12 Click on a row | Works the row's control when that is one clear thing (a switch, a checkbox, a radio button, a dropdown, a way to another page). With a slider, several choices, several controls or a red button, only the control works. Done in step 1. |
| 13 Dialogs and Undo | Undo and the pill; a dialog only for what cannot be undone, or to ask for words. Steps 4 and 7. |
| 14 The message | Stays until you do something else. Step 7. |
| 15 Grey, not gone | Greyed in the menu. Step 3. |
| 16 Submenus | Beside the menu, the tray's too. Step 3. |
| 17 Four choices | Board 89 is about the window bar and draws Calendar's four side by side, so they stay. Elsewhere four or more are a dropdown. |
| 18 Red in menus | Only for what cannot be undone: Calendar's Delete becomes plain. Step 3. |
| 19 Red buttons | The pale one everywhere. Step 2. |
| 20 Tooltips | On every button that is only an icon, in the shell too. The window's own three are not on the boards: none. Step 7. |
| 21 The plus | After the tabs. The one in the bar is not on the board and was the owner's wish: it stays. |
| 22 Three dots | Always last. Board 89, about the bar, draws Settings without them: none there. |
| 23 Search and main button | At the right in new apps; board 89 draws today's apps as they are. |
| 24 First day of the week | Where the system says. Step 8. |
| 25 A long path | Drops the middle. Step 6. |
| 26 Sorting | A second click turns the order. Step 6. |
| 27 Notification buttons | Two at most; what an app sends beyond that is reached from the notification's menu. Step 7. |
| 28 Shrinking | The boards show only a colour: it goes. Step 2. |
| 29 Nothing under 13 | Raised, but for week numbers. Each part as its step comes. |
| 30 Icon lines | 1.7; the window's three buttons keep 2 (board 89). Step 2. |
| 31 Sidebar glyph | 19 (board 73, about sidebars). Step 5. |
| 32 Middle slider | Knob 17 on a track of 5. Step 2. |
| 33 Empty page | 34. Step 7. |
| 34 Count | 17. Step 7. |
| 35 Colour dots | 25, 13 apart, round. Step 7. |
| 36 Radio button | The hole. Done in step 1. |
| 37 Row heights | The boards': 47 and 55, list 55, table and tree 34. Rows on a page in step 1, the others in 5 and 6. Quick settings' lists are not on the boards and stay. |
| 38 Other numbers | Those the boards use themselves are allowed, and no others. |
| 39 Disabled | No fill, a line; the ticked checkbox and radio button stay filled grey (board 71, about them). The radio button in step 1, the rest in 2. |
| 40 The shell's panels | They take the shared parts and keep their glass values (the boards show windows only). |
| 41 Lock and login | Not on the boards: they stay as they are. |
| 42 The file dialog | Not on the boards: its look stays, but it uses the shared parts as each is built. |
| 43 Other accents | Not on the boards: they stay as they are. |
| 44 Text on the accent | #0B1F1E; the line in CLAUDE.md is for its owner to change. |
| 45 Values of one app | Rule 1 of board 75: they move to sash-theme or sash-ui. Step 9. |

The questions as they were asked. Each one: what the board says, what was decided before and where, and what the choice
changes.

### A. These change how the desktop looks

1. **Grey boxes in Settings.** Board 73: rows sit on the page with a line between them,
   "never in a grey box". Before: grouped rows are a raised card, r13 with a line (docs/design.md,
   mockups 08 to 13, 2026-12-12, kept with 40 to 47, 2026-12-16). The board: every Settings page
   changes, and System monitor's startup page. The older: rows keep their card and the board is
   wrong on this.
2. **How wide a page is.** Board 73: rows at most 620. Before: Settings 780, centred
   (2026-12-12), Calendar's list 820 (2026-12-22). 620 gives shorter lines and more empty space;
   the Disk Map, theme cards and the lock screen editor need more than 620, so they would have to
   be an exception. The board does not say left or centred.
3. **The page's frame.** Board 73: the page touches the bar and the window's edge, and only the
   corner between bar and list is round (13). Before: Settings' page is a card with r10 and a
   margin of 8 (2026-12-12). Files is already like the board. The board: Settings loses its card.
4. **When the sidebar hides.** Board 75: under 900 wide the sidebar hides and buttons become
   icons; under 560 one part at a time. Before: it hides when the page beside it would be under
   377, Settings 472, Calendar 528, Files at 720 (2026-12-19, 2026-12-25), so most hide near 611. The
   board: sidebars go sooner, also in a half-width tile, and all apps alike. "One part at a time"
   is new and only fits apps with a list and a page.
5. **The scroll bar that disappears.** Board 73: it shows while you scroll and is gone a second
   later. Before: "No hidden controls" (CLAUDE.md, "UI"); the bar shows whenever something is out
   of view (docs/design.md, 2026-12-19). The board is calmer; the older always shows that there is
   more. Getting wider at the edge and dragging it fit either way.
6. **Dimming the window bar.** Board 74: a dialog dims the whole window, the bar too. Before:
   "Dialogs darken the window under the bar, not the bar: it can still be moved and closed"
   (docs/design.md, "WINDOW BAR", 2026-12-25). sash-wm draws the three buttons, so dimming them
   needs a change there. Would the window still move and close then?
7. **Dialog width.** Board 74: 440 with 26 inside, title 21. Before: Files' archive dialogs are
   377 with 21 and a 17 title (design 88, 2026-12-25), the Terminal's too (design 91, 2026-12-26), and
   the password, permission and screen sharing prompts are 377. One size for all, or a small and a
   large one?
8. **Tabs with no room.** Board 73: at least 121 wide, then the row scrolls. Before: tabs in the
   window bar go down to 89, then the rest is behind the three dots (docs/design.md, "WINDOW BAR",
   2026-12-25, PROPOSAL). Files' row under the bar already scrolls. Scrolling keeps them in one
   place but needs room beside the 55 that stay free to drag; the menu hides some.
9. **A field you click.** Board 72: a mouse click gives a field its ring, on the field's edge.
   Board 70: the ring is for the keyboard only, 3 away. Before: only the caret shows (docs/design.md,
   2026-12-14). The two boards disagree. A ring makes it plain where you type; with none, the caret
   is the only sign.
10. **Today in the calendar.** Board 72: today is accent text and the chosen day is filled.
    Before: today is on a filled accent circle, chosen days on a white band (designs 66 and 67,
    2026-12-22; the clock panel, design 81, 2026-12-23). Only for the new date field, or for Calendar
    and the clock panel too?
11. **How rounded a corner is.** Board 70: five fixed corners (5, 8, 13, 21, 26). Before: the
    shorter side times 0.236, 21 at most, with exceptions set by hand (docs/design.md, frozen
    2026-11-07; CLAUDE.md, M18c). A button of 34 is 8 both ways, but the rule gives a 17 checkbox 4
    and a menu 21. May the five numbers replace the rule? Files' field of 39 would be 8, not 9.

### B. These change how something works

12. **Click anywhere on a row.** Board 73: a click anywhere on a row works its control. Now only
    the control does. The board is easier to hit, but a stray click changes a setting. What should
    it do on a row with a slider, with three choices, or with a red button?
13. **Dialogs against Undo.** CLAUDE.md, "UI": confirmations only for destructive actions, Undo
    instead of dialogs. Board 74 agrees, but adds small dialogs with fields, and a pill that asks
    questions. Files asks in the pill (design 87, 2026-12-25); Settings and Software ask in a dialog.
    One way for all? If so, which?
14. **How long the message stays.** Board 74: until you do something else. Before: Calendar's is
    gone after 8 seconds (2026-12-22, PROPOSAL); Settings puts Undo in a row and keeps it while the
    page is open. The board: all three behave as Files does, and Settings' Undo moves.
15. **Grey, not gone.** Board 74: what cannot be used now stays in the menu, greyed. Before: many
    menus leave it out: the dock and the launcher show New window and Force quit only while the app
    has a window (2026-12-16, 2026-12-22). Files already dims (2026-12-25). The board: the dock's menu
    gets longer, with greyed rows for an app that is not open.
16. **Submenus.** Board 74: beside the menu. Before: an app's tray menu replaces its rows and has
    a Back row (2026-12-13). The dock and Files open beside. Change the tray's too?
17. **Four choices.** Board 71: two or three choices side by side, four or more a dropdown. Board
    89 draws Calendar's Day, Week, Month and Schedule side by side, as built (2026-12-25). Keep that as
    an exception, or make it a dropdown?
18. **Red in menus.** Board 74: red only for what cannot be undone. Now Calendar's Delete is red
    though it has Undo. Plain, or red?
19. **Red buttons.** Board 71: a pale red fill with red text. Before: System monitor's warning has
    a solid red button (mockup 28, 2026-12-15). Keep it, or the pale one?
20. **A tooltip on every icon.** Boards 70, 71 and 74 want one on every button that is only an
    icon. No earlier decision; only the tray has a name label. In the dock and the launcher too, or
    in apps only? The window's own three buttons are drawn by sash-wm; should they have one?
21. **The plus for a new tab.** Board 73 has the plus after the tabs, and tabs from the second one
    on. Owner, 2026-12-26: the plus is always in Files' and the Terminal's bar. Files has both. Is
    the one after the tabs then still wanted?
22. **Three dots, always last.** Boards 73 and 89: the app's menu is always there. Settings has
    none, and 89 draws it so too. Should Settings get one, with what in it?
23. **Search and the main button.** Board 75: at the right of the bar. Before: search is in the
    middle in Gallery, Software and System monitor (design 89 and their own, 2026-12-25), in the
    sidebar in Settings (board 73 draws that one too). Only for new apps, or move them?
24. **The first day of the week.** Board 72: where the system says. Before: Monday, always
    (docs/design.md, lock screen widget, 2026-12-15; Calendar). Read from the language settings, or
    stay with Monday? A setting would need your yes.
25. **Which parents a long path drops.** Board 73: the ones in the middle. Before: the first
    ones, behind "…", the last four stay (design 87, 2026-12-25, PROPOSAL). The board always shows
    where the path starts.
26. **Sorting.** Board 73: another click turns the order around. System monitor has one order per
    column, and Software's table has none. Add it to both? That would be a new thing the app does.
27. **Buttons on a notification.** Board 74: up to two. Before: up to three, the third More with a
    menu, eight in all (2026-12-20, kept 2026-12-23). Two means more goes behind something, or is lost.
28. **Pressed things shrink by 1.** sash-ui does this now; the boards show only a colour. Keep it?

### C. Small sizes

29. **Nothing under 13.** Board 70: except week numbers. Now smaller: Calendar's smallest text 12,
    the lock screen's small month 12, the launcher's "New" and small initials 11, Calculator's raised
    figures 11. Raise them, or allow these?
30. **Icon lines.** Board 70: 1.7. Now: Tabler's own 2 in the shared set; docs/design.md has 1.7,
    1.75, 1.8 and 2 in different places. One for all? The window's three buttons stay 2 (design 89).
31. **Sidebar glyph.** Board 73: 19. Board 70: rows 17. Now 15 in Settings, 17 in three apps, 19
    in Files (design 87).
32. **The knob of a middle slider.** The board keeps 17 on a track of 5; now 13 on 3 (Gallery,
    mockup 25).
33. **The empty page's picture.** Board 74: 34. Files has 44 (design 87, 2026-12-25), and round
    buttons there.
34. **The count.** Board 74: 17 high. The dock's is 19 (design 76, 2026-12-23).
35. **Colour dots.** Board 72: 25, 13 apart. Settings 29 (2026-12-12), Calendar 29 to 33 and
    square with a tick (designs 66 and 67). Calendar's squares too?
36. **Radio button.** The board has a hole in the middle; the mockup from 2026-12-12 a tick.
37. **Row heights.** Board 73: rows 47 or 55, list rows 55, table rows 34, tree rows 34. Now the
    Text Editor's tree is 29 (design 17), quick settings' lists are 39 (design 80), Software's 60 and
    81 (designs 62 to 65), Calendar's 60 and 66. Which of these designs should give way?
38. **Numbers outside the row of numbers.** Board 70 has 2, 3, 5, 8, 13, 21, 34, 55; the boards
    themselves use 10, 16, 26, 28, 38, 44, 47 and 96, corners of 6, 10, 17 and 22, and text of 26 for
    a code, which is not one of the eight sizes. Are these the allowed exceptions, and no others?
39. **Disabled things.** Board 70: they lose their fill. Board 71 still draws a disabled ticked
    checkbox and radio button filled grey. Files' dialog buttons are dimmed to 45% (design 88). One
    look for all, and is the tick box an exception?

### D. How far this goes

40. **The shell's panels.** The dock, launcher, quick settings, clock panel and toasts follow your
    designs 76 to 81 (2026-12-23): on glass, pointing adds 8% and chosen is 12%, where board 70 says 5%
    and 8%. Should they take the shared parts and keep their glass values, or change to the boards'?
41. **The lock and login screens.** You asked that they keep their own values (2026-12-24, for the
    glass edge). Do they stay outside this work, apart from what they already share?
42. **The file dialog.** You kept its older look when Files changed (2026-12-25). "A step isn't done
    while an app still has its own" would change it. Should it now look like Files?
43. **Other colours of accent.** Board 70: only teal and blue have a light value. In light, the
    other six use their dark colour (docs/design.md: "not drawn yet"), which is pale on white, for
    rings and text most of all. Draw them, or leave them?
44. **An old line in CLAUDE.md.** M18b says text on the accent is #14181B. The boards, the code and
    docs/design.md say #0B1F1E. May that line be corrected?
45. **Values that belong to one app.** Rule 1: no size is written in an app. A calculator's key or
    an hour in Calendar is no shared part. Should those move to sash-theme too, or may an app keep a
    named value that docs/design.md lists?

## 4. The steps

Since 2027-01-01 there is more between and after these steps: section 6, "The order from here".

One at a time, each with the whole check, docs/design.md, before and after pictures, and a
stop. A step ends when the old versions are deleted. Board 75's order is kept with two changes:
the window of all parts comes first, as the owner asked, and the states of the parts we have
come before the menus, because everything after is made of them.

Already done, so left out: colours, type, times and curve, wheel gliding, the window bar, the
path in Files, tabs in the bar, hiding sidebars.

1. **The window of all parts; section, row, radio.**
   - The window is an example of sash-ui: `sash-ui/examples/components.rs`, started with
     `cargo run -p sash-ui --example components`. An example is never installed and is in no
     program, so it needs no new crate, setting, key or name. It shows every part in every
     state, dark beside light, with a scale of 1, 1.5 or 2. It runs as an ordinary app, so it
     sets its own theme. The Terminal has an example already.
   - Absence is proven twice: `tools/check-release.sh` looks for a marker text in every release
     program (and finds it in the example, so the check cannot go stale), and
     `tools/install-sash.sh` must not name it.
   - The same page builder makes the test pictures.
   - Apps: Settings, System monitor's startup page, Software's update rows, Gallery's and
     Files' facts, the log out dialog.
   - Risk: large. Every Settings page moves, and its search outline and keyboard order with it.
     Needs 1, 2, 3, 12, 36.
2. **Buttons and choices in every state.** The switch's knob slides; disabled looks; quiet
   button, button with a glyph, with a menu, working; the checkbox's line. `Node::button` goes.
   - Apps: all, the shell's prompts too. Risk: small changes in many places; words that were
     13/400 become 13/500 and wider. Needs 11, 19, 28, 32, 39, 40.
3. **One menu**, with submenus, keys, ticks, typing to a row; for a dropdown, a right click and
   the three dots, in a window or on a popup surface.
   - Apps: Files, Disk Map, Software, Calendar, System monitor, Calculator, Text Editor,
     Gallery, Terminal, the dock, desktop, tray, toasts, screenshot tool. Risk: the highest. The
     dock's menus have live window pictures and Force quit's two presses. Could be two steps:
     apps, then the shell. Needs 15, 16, 18.
4. **One dialog**, with a shadow, buttons as wide as their words, Enter and Escape.
   - Apps: Files, Terminal, Text Editor, System monitor, Calendar, the shell's five prompts.
     Risk: the password and permission prompts must keep their guards (Cancel first, nothing
     shown while locked). Needs 6, 7, 13, 41.
5. **Page frame, sidebar, tree.** Apps: all with a sidebar, and the file dialog if it joins.
   Risk: the smallest window sizes and their tests. Needs 3, 4, 31, 37, 42.
6. **Tabs, path, table.** Files' and the bar's tabs become one; the Disk Map's path; the four
   tables. Risk: dragging tabs, and speed in long lists (100 000 files). Needs 8, 21, 25, 26.
7. **Tooltip, message at the bottom, progress, empty page, banner, count, avatar, colour
   choice.** Could be two steps. Risk: a tooltip is a new surface with its own timing, and must
   never cover a drag or show over the lock screen. Needs 14, 20, 29, 33, 34, 35.
8. **Fields**: ring on a click, label and error, Caps Lock line, text area, number, date and
   time, popover. Apps: Files, Calendar, Settings, the prompts. Risk: the text area is new text
   code. Password fields must still say they are secret. Needs 9, 10, 24.
9. **Scroll bar, and the last ones.** The bar that widens and can be dragged; the helpers and
   constants left in apps; a check that fails when an app writes a colour, corner or text size.
   Needs 5, 45.

In every step: names and roles for the screen reader (with new roles where section 1 says one
is missing), 0 frames at rest, nothing moves with Animations off, and frame times measured
again in Files and Settings.

## 5. Not verified

- The table comes from reading the code. No app was started and nothing was measured.
- The counts of places and constants are from a search, not a list by hand.
- The owner's README and its pictures of single parts have not been seen.

## 6. Boards 95 to 99 (2027-01-01)

The owner sent six more boards. Not to be built all at once: steps 3 to 9 of section 4 first, and
most of these only when an app needs one. Nothing in this section is built. Board 100 is an
example app and has no parts of its own.

State: **partly** means that sash-ui has a piece of it; **apps** that only apps have it; **new**
that nothing does. The last column is what the board asks for that no code has today.

### Layout and moving around (board 95)

| Part | State | What sash-ui has | Apps with their own | What is missing |
| --- | --- | --- | --- | --- |
| Split view | new | `sidebar.rs` only knows docked, hidden and over the page | Fixed widths: a sidebar of 233 in seven apps | The line that moves, arrows by 8, closing at the smallest width, remembering it |
| Folding section | partly | `GroupHeading` (34 high, arrow 13, a count, "Select all"), for lists | System monitor's group rows (do not fold), the Text Editor's tree | One for a page: 47 high, arrow 15, what is in it at the right, the slide of 233 ms |
| Grid of tiles | apps | `Ui::place_rows` builds only the rows in view | Files (cells from 153), the file dialog (134), Gallery (justified rows), Software (1 to 3 columns), the launcher (6), the desktop, the emoji picker | Smallest and largest width, 13 between, arrows in four directions; each app has its own. Software's and the launcher's build every tile |
| A page you go into | partly | `add_sub_header` (the name over the title) | Settings, Software, Files, Gallery's viewer | The slide. Settings has no Alt+Left. The mouse's back button reaches no app: sash-ui drops every button but three. No swipe |
| Steps | new | Nothing | None | All of it |
| Find bar | apps | Nothing | Text Editor (field 170, 13 from the top and 21 from the side), Terminal (field 118, 8 away, with a shadow) | One of them. In the Terminal Enter goes up, on the board to the next. The Text Editor's has no close button |
| Details panel | apps | `add_fact` for the lines | Files 280 wide, Gallery 300, System monitor 340, Calendar 400 or a card of 343 | 233 for all. With no room they hide; the board opens it over the page under 900 |
| Tool row | new | The window bar's row, with the three dots for what does not fit | Gallery's edit strip (89 high), the screenshot tool (50) | 44 high, lines between groups, one stop for Tab |

### Text, and more fields (board 96)

| Part | State | What sash-ui has | Apps with their own | What is missing |
| --- | --- | --- | --- | --- |
| Text on a page | new | Labels, which cannot be selected | The Text Editor's page and the Terminal can be selected; Software has single links | Selecting and copying, links inside a text |
| Formatted text | partly | sash-text's `StyledText`: bold, italic and underline, from notifications | Notifications. Software's release notes are plain and lose their list marks | Markdown: headings, lists, quotes, code, pictures |
| A value to copy | apps | `set_clipboard` | Files' Properties (24 x 24, a tick), "Copy details" in Settings and System monitor, Calculator | One part, 34 high, that drops the middle. Settings' network addresses cannot be copied |
| Rename in place | apps | `select_field_prefix` | Files (28 high), the desktop (34), the launcher's folders | One part. A click away throws the name away in Files and keeps it in the launcher; the board keeps it |
| Undo, and a field's menu | new | A field has no undo, no menu, no copy or cut, and its caret is always at the end | The Text Editor's page (10 000 steps). Files, the desktop and Calendar undo 34 steps of their own. Paste works in the Text Editor's, the Terminal's and the Calculator's fields | Moving in a field and selecting a part of it must come first. Then one history for each window, redo, the menu |
| Search with suggestions | apps | `add_menu` with a search box inside | Software (rows 34 and 55), the launcher (grey text in the line), Settings' keyboard layouts (six buttons) | The list under a field, six rows, the first one ready |
| Chips in a field | new | Nothing | None | All of it |
| File or folder | new | sash-files' `open_file` asks for the file dialog | Settings' wallpapers, Files' "Extract to"; the lock screen's folder is a dropdown of known folders | The row, and dropping on it |
| Colour picker | new | Nothing | Fixed dots in Settings and Calendar | All of it. Picking from the screen needs sash-wm |
| Slider with two ends | new | The slider with one | None | All of it |

### Lists you work in, and dragging (board 97)

| Part | State | What sash-ui has | Apps with their own | What is missing |
| --- | --- | --- | --- | --- |
| Selecting several | apps | `Node::checked` | Files, the file dialog, the desktop (Ctrl, Shift, Ctrl+A); Gallery by a Select button only | Neighbours joined into one shape, checkboxes on rows, the same keys in Gallery |
| Selection box | apps | Nothing | Files and the desktop, both as the board but for the corner (3) | One of them; the page scrolling near its edge; the file dialog and Gallery have none |
| Moving rows | apps | `Ui::lift` and `slide_from` | Files' tabs and favourites, the dock, the launcher, the tray | The handle, Space to pick up. Tabs in the Text Editor and the Terminal cannot be moved |
| Columns you can change | new | Nothing (the table is step 6) | Fixed: Files 144 and 72, the file dialog 170 and 90, System monitor five of 124 | Widths by dragging, a double click, choosing columns, remembering them |
| Dragging things | partly | `start_drag`, `accept_drops`, `drop_action`: between apps, copy and move | From: Files, the desktop, the tray, the launcher. To: Files, the desktop, the dock, the Terminal | One look. Files holds a picture of 55 with a grey count of 21, the desktop one in the accent of 19; neither shows copy or "not here". A folder that opens after a second |
| A place to drop files | new | Nothing | None | All of it |
| A long list from a server | new | Nothing | Software shows more of what it already has | All of it |

### Graphs, pictures and loading (board 98)

| Part | State | What sash-ui has | Apps with their own | What is missing |
| --- | --- | --- | --- | --- |
| Line graph | partly | `Canvas::area_chart`: one line and its fill | System monitor `Chart`: more lines, a grid, gaps | The value you point at, arrow keys, numbers at the right |
| Bars | new | `level_bar` is a slider | Gallery's histogram | All of it |
| Parts of a whole | apps | Nothing | Settings' Storage (13 high, 2 between) and System monitor `PartsBar`, the same bar twice | One of them, with the list under it |
| Picture view | apps | Nothing | Gallery (steps from 1 to 4, buttons, dragging); Software's screenshots (no zoom) | The wheel where you point, a double click, buttons that fade, checks behind what is see-through |
| Video and sound | partly | `seek_track` | Gallery (55 high, r21, 34 from the edge, up to 760 wide); quick settings and the lock screen for other apps' music | r13 and 13 from the edge, hiding after 2 seconds, what is loaded, the small picture of a moment |
| Picture choice | apps | Nothing | Settings' theme cards (131 high, r13), wallpapers (89 high, r13), and the lock screen's copy of the wallpapers | One of them, 155 x 96 with r8 |
| Loading page | apps | The ring | Software's still shapes; Gallery and the file dialog say it in words; Files shows nothing | One of them, after a wait, with a line and Stop after 5 seconds |

### Windows every app has (board 99)

| Part | State | What sash-ui has | Apps with their own | What is missing |
| --- | --- | --- | --- | --- |
| About | new | Nothing | Settings' About is about Sash | All of it, and a list of licences that makes itself |
| Keyboard shortcuts | partly | `add_keycap`; a menu row can show its keys | Settings lists the desktop's | Each shortcut said once. Today an app's keys are in its key code and again in its menus |
| Save changes? | apps | `add_dialog`, with two buttons | Text Editor (440, r13, all three together). The Terminal asks about running programs. Gallery's Cancel drops an edit without asking | The third button, alone at the left; the list of files |
| Something went wrong | apps | `add_dialog` | Text Editor (a text and OK), Files (its pill or card); the others say it on the page | Details that fold and can be copied, the button that helps |
| An app's own settings | new | The rows | None as a window; a few choices in menus | The window, Ctrl+comma, one file for each app |
| Open and save | partly | `start_file_chooser` is the shell's only. An app asks the portal, through sash-files | The dialog is Files'. Settings and Files use it to open. The Text Editor has you type the name, to open and to save | A way to save, the Text Editor using it, the last folder for each app |
| Signing in | new | `add_password` | None; no app keeps a password | All of it, and a way to the password store |

Of the 39 parts, 8 are partly in sash-ui, 15 only in apps and 16 nowhere.

The segmented control of board 71 changed too: its fill slides. That is built (2027-01-01), for
`add_segmented` and for the choices in the window bar. The dock's workspaces, quick settings'
Layout and the launcher's Pinned and All apps use `add_segmented` now. The screenshot tool keeps
its own look (docs/design.md): it has no clock, so nothing in it can move.

### Where a board says something else than before

Asked, not answered:

1. **The default accent.** Board 70 now says blue is the default and teal the last one. Before:
   teal (CLAUDE.md, M18b; docs/design.md; the code).
2. **The count.** Board 97: 19 high on what you drag. Board 74: 17.
3. **When waiting shows.** Board 98: a loading page after 300 ms. Board 74: nothing under half a
   second. Possibly two rules, one for pages and one for the bar and the ring.
4. **About in Settings.** Board 99: the last row of every app's three dots. Board 89 draws Settings
   without them (answer 22).
5. **The text area.** Step 8 has it among the fields (board 75, step 5). Board 75 now also has undo
   first and text over several lines, with input methods, after it (its step 7).

Against older designs, not against a board. Each is asked when its step comes:

- Video controls: board 98 has r13, 13 from the edge and a knob of 17; mockup 25 and docs/design.md
  r21, 34 from the edge and a knob of 13.
- Details panel: board 95 has 233; Files 280 (design 87), Calendar and System monitor wider.
- Theme and wallpaper pictures: board 98 has r8; docs/design.md r13.
- The Terminal's find bar: Enter goes to the next on board 95, to the one above in the Terminal.

### The order from here

1. Steps 3, 4 and 5, as in section 4.
2. **Dragging things** (board 97), before step 6, because tabs are dragged: the chip, the count, the
   places that light up, the line, copy and "not here", the folder that opens. Files and the desktop
   take it and lose their own. Only this part of board 97.
3. Steps 6, 7, 8 and 9. The text area in step 8 waits for question 5.
4. **Undo in every field**, with moving and selecting inside a field, copy, cut and paste, and the
   field's menu. Then text over several lines with input methods (board 75).
5. **The windows every app has** (board 99).
6. **The starting app** (board 100).
7. Everything else when the first app needs it, not before.

What was not checked: this comes from reading the code; no app was started for it.
