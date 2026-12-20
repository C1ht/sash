# Notifications redesign: investigation (mockup 58)

Status: investigation only (2026-12-20). Nothing is built. The owner asked, with mockup 58
"Notifications every kind, with dimensions", "can you overhaul notifications and do so
they're like this?". CLAUDE.md, "Working rules": a new area is investigated and reported,
then work STOPS for approval.

The mockup was read as data: the artboard's inline styles and its `<helmet>` block, its
annotation tables ("Sizes and style", "Behaviour", "What an app sends", "Back to front")
and its pictures. None of its files is in the repository. Its values are in
docs/design.md under "NOTIFICATIONS (mockup 58)", marked PROPOSAL until the owner accepts
them.

Sources:
- the mockup;
- sash-shell/src/notifications/ (mod.rs, banner.rs, server.rs, tests.rs),
  sash-shell/src/shell/notify.rs, popover.rs (B4b's list), shell/screenshot.rs and
  screenshot_tool.rs (the card), drive_notes.rs and shell/drives.rs (drive notices), and
  lockscreen.rs;
- docs/design.md (PANELS, the B4 and B4b PROPOSALS, LOCK SCREEN, SCREENSHOT TOOL
  (mockup 56));
- docs/notifications-investigation.md;
- the Desktop Notifications Specification 1.3 (as cited there), and the KDE and dunst
  extensions the mockup names.

All sizes are logical px at 1x. The mockup draws its cards at 2x and two close-ups at 3x;
its numbers are 1x values.

## 1. What the mockup shows

### 1.1 The frame: one toast, every kind

The frame is the same for every kind. Each kind adds one thing to it.

| Part | Value (1x) | Token match |
|---|---|---|
| Width | 377 | as today |
| Padding | 13 all round | as today |
| Radius | 21 | as today |
| Glass | tint #15191C at 62%, backdrop blur 55, saturation 135% | "Glass, changed" (2026-12-15): tint, Medium blur, 135% (the compositor draws 110%: known) |
| Edge, back to front | 1 soft shadow 0 21 55 black 25%; 2 contact shadow 0 1 2 black 20%; 3 outer line: a 1 px ring just outside the shape, black 8%; 4 the glass; 5 inner line: a 1 px ring just inside, white 8%; 6 top highlight: the shape less itself moved 1 px down, white 10% | PANELS glass: inner edge 8%, outer edge 8%, highlight 10%, shadows "glass panels 0 1 2 20% + 0 21 55 25%". **No surface draws shadows yet** (design.md, volume indicator note). |
| Edge rules | shadows and the outer line are outside the shape only (nothing under the glass); the shape is snapped to whole pixels first; every line is 1 px at 1x and grows with the scale; no line takes layout room; at the top, lines 5 and 6 add up to about white 17% | new, as words |
| Font | DM Sans (the mockup's font; also the lock screen's and the screenshot tool's) | banners use Manrope today |
| Text colour | white 92% | text token |
| Layout | icon column, then 13, then the text column (304 wide) | icon 21 in a header row today |
| App icon | 34 square (the mockup's sample icons are 64-grid icons drawn at 38.86 so their 4 px margin is cropped; Sash draws theme icons as given) | 21 today |
| System notice icon | a plate 34, radius 8, white 8%, the glyph 21 at a 1.7 stroke, white 85% | plate: overlay 8%; glyph: screenshot tool "white 85% on dark glass" |
| Critical glyph | the system glyph in rose #F2879B (stroke 1.63 on the battery glyph) | danger token #F2879B (light #B4233F) |
| Type | every line 13, line height 1.35 (17.55) | the screenshot card already rounds 13 at 1.35 to 18 |
| App line | the app name, white 72%, left; the time, white 55%, right, never wrapped; 8 between them | glassed secondary 72%, glassed tertiary 55% ("notification times") |
| Title | 13 / 600, at most 2 lines, then cut | 1 line today |
| Body | 13 / 400, white 72%, at most 3 lines; opened, at most 8 | 2 lines today, primary colour |
| Count line (a pile) | "3 more from Telegram", 13, white 55% | new |
| Time words | "now", "2 min ago", "4 min ago" on toasts; "14:31" in the list | the local time of day today |

Heights follow from that. With L lines in the text column (the app line counted), a toast
is 26 + 17.55 × L high, or that plus 47 (13 + 34) with buttons. The 3x close-up: app line,
title and 2 body lines are 70.2, so 13 + 70.2 + 13 + 34 + 13 = 143.2, drawn "143". The
smallest toast (app line and title) is 61.1.

### 1.2 Every kind drawn

| # | Kind (mockup heading) | What it adds or changes |
|---|---|---|
| K1 | The parts (3x) | the frame: Thunderbird, "Maya Okafor", 2 body lines; buttons Reply (accent) and Mark as read |
| K2 | Under the pointer (3x) | the time gives way to two buttons at the top right: "Show all of the text" (chevron down) and Close; the countdown waits |
| K3 | A title alone | app line and title only |
| K4 | A title and a line | "the usual case" |
| K5 | Long text | the body cut after 3 lines |
| K6 | Opened | up to 8 body lines; the chevron turns up ("Show less") beside Close |
| K7 | A long title | the title in 2 lines at most |
| K8 | One button | it takes the whole width |
| K9 | Two, one of them Reply | Reply in the accent: it opens a field in the toast |
| K10 | Three | the most that sit side by side |
| K11 | More than three | the third becomes "More" with a chevron 13 (5 after the label); it opens a menu with the rest |
| K12 | Replying | a reply field and Send take the buttons' place; Enter sends, Esc brings the buttons back |
| K13 | A picture from the app | a 55 square picture at the right of the text; the app icon stays |
| K14 | The screenshot card | the system's own card, where the picture leads (mockup 56's card) |
| K15 | In progress | a bar, Cancel beside it, and what is left under it; no countdown |
| K16 | Finished | the same toast changes in place, with "Show in Files"; it leaves after 5 s |
| K17 | Failed | it says in words what went wrong ("Show details") and waits in the list |
| K18 | Now playing (3x) | cover 55, title, artist, player; previous, pause and next |
| K19 | Paused from it | the glyph turns to play; the toast stays 5 s more |
| K20 | No cover, long names | a music-note plate in the cover's place; each name on one line, cut |
| K21 | Only play and pause | a player that cannot skip shows one button |
| K22 | Normal (system) | "Devices": the drive notice with Open and Eject; a sound, 5 s, then the list |
| K23 | Low | "Bluetooth: Studio headphones connected": no sound, not counted as new |
| K24 | Critical | "Power: Battery at 5%": the rose glyph; Close always shows (no time); stays until closed; passes Do not disturb |
| K25 | Several from one app | one pile: the newest, "3 more from Telegram", two glass edges under it |
| K26 | After Do not disturb | one summary: the moon glyph, "6 notifications came in", "From Telegram, Discord and Thunderbird.", "Show them" |
| K27 | On the screen | top right, 21 from the top and the right, 13 between toasts, newest on top, three at most (a pile counts as one) |
| K28 | In the list | "behind the clock": the calendar popover's list. Header, Clear all, cards with critical first then the newest, list piles, a card with a picture, a card under the pointer with Clear |
| K29 | A group, opened | a pile opened in the list: a group line (the app, Show less, Clear the app), its cards without the app line, 13 under the group |
| K30 | The edge (13x) | the six layers of the edge on dark and on bright wallpapers (section 1.1) |

The mockup has no lock screen view, no Do not disturb switch view, no empty-list drawing
(only the words "No notifications, where the cards would be") and **no light
appearance**. Every light value below is a PROPOSAL.

### 1.3 Values per part

**Buttons (K1, K8 to K11, K16, K17, K22, K26).** One row, 13 under the text. Buttons
are 34 high, radius 8, 8 apart, and share the width (flex 1, min width 0). The fill is
white 8% (overlay 8%), the label 13 / 500. Reply is the accent #5EC4BE with
#0B1F1E at 13 / 600 (the on-accent text). The buttons come in the app's order and stay
quiet: only a reply typed in place takes the accent.

**The More menu (K11).** 178 wide, its right edge 13 in from the toast's right, 5 under
the button. Fill #262C31 (the popover token), radius 13, padding 5. Shadow 0 1 2 black 25%
+ 0 13 34 black 45%, an inner line of white 10%, no outer line. Rows 34 high, radius 8,
padding 0 10, 13 / 500 white 92%. This is the dock menus' style (power menu: 208 wide,
the same rows). The mockup's menu holds Dismiss, Decline and Email the guests.

**The reply field (K12).** 34 high, radius 8, fill black 22% (new), an inset line of 1.5
in the accent, padding 0 10, the text 13 white 92%. Send is 34 square, radius 8, the
accent, with an arrow-up glyph 17 at a 2 stroke in #0B1F1E. The field and Send are 8
apart.

**Close and Show all (K2, K6, K24).** 21 square, radius 6, white 12%. The glyph is 13 at
a 2 stroke, white 85% (close, chevron down, chevron up). They sit 10 from the top and the
right of the toast, 5 apart, in the time's place.

**The picture (K13).** 55 square, radius 8, cover-fit, 13 from the text, at the top of
the row on the right. A line of its own: a 1 px ring outside the picture, white 14%.

**The progress bar (K15).** In the text column under the title: a row 21 high, gap 8.
The track is 5 high, radius 3, white 12%; the fill is the accent, radius 3. Cancel is 21
square, radius 6, white 8% (the close buttons are 12%), with the close glyph 13. Under it
one line, 13, white 72%, tabular figures, two parts at the left and the right ("1.2 of
3.4 GB", "About 2 minutes left").

**The screenshot card (K14).** The picture is 111 x 89 in the mockup (design.md: 89
high, 55 to 144 wide to suit the shot), radius 8, on white 6% with a 14% line. Then 13 to
the text column, centred: "Screenshot saved" 13 / 600, "Copied to the clipboard" white
72%, "Pictures / Screenshots" white 62%. 13 under it: Open and Show in Files share the
width; Delete is 34 square with the trash glyph 17 at a 1.7 stroke, white 85%. This is
what is built from mockup 56.

**Now playing (K18 to K21).** One row, centred, gap 13, height 13 + 55 + 13 = 81.
- The cover: 55, radius 8, the 14% picture line.
- The names: 168 wide, three lines of 13, each on one line with an ellipsis. Title 600,
  artist white 72%, player white 55%.
- The controls: 34 square each, side by side, transparent. Under the pointer: white 8%,
  radius 8. Glyphs at a 1.8 stroke, white 96%: previous and next 17, pause and play 21
  (the pause bars at a 3.4 stroke).
- No cover: a plate 55, radius 8, white 8%, with a music-note glyph 21 at a 1.7 stroke,
  white 85%.

**The pile on the screen (K25, K27).** Two glass edges under the toast. The first is 13
in from each side, 8 lower, tint at 48%. The second is 26 in, 16 lower, tint at 34%.
Both are radius 21, 55 high (only the parts below the toast show), with the same blur,
inner line 5 only (white 8%) and no shadows. The toast's slot is 16 taller.

**The stack (K27).** 21 from the top and the right (today: 13). 13 between toasts
(today: 8). The newest is on top, three at most (a pile is one).

**The list (K28, K29),** inside the calendar popover (377 wide, padding 21, radius 21,
the glass).
- The header: 34 high, pulled up 8 (margin-top -8). "Notifications" 17 / 600, then 8 to
  "6 new" 13 white 55% on the same baseline. At the right, "Clear all" is a bare text
  button, 13 white 72%, with no fill (today it has the footer's 8% fill).
- A card: radius 13, white 8%, padding 10 13 10 10, gap 10. Icon 34 (or the system
  plate). The first line is the title 13 / 600, one line with an ellipsis, and the clock
  time 13 white 55% at the right. Then the body 13 white 72%, at most 2 lines. Then the
  app's name 13 white 55%. A picture sits at the right: 34 square, radius 8, the 14% line.
  Cards are 5 apart.
- A card under the pointer: the time gives way to Clear, 21 square at 8 from the top and
  the right, white 12%, the close glyph 13.
- A pile in the list: two edges under the card, 8 and 16 in from the sides, 5 lower each,
  34 high, radius 13, white 6% and white 4%. Its count line reads "3 more from Telegram".
- An opened group: a group line 34 high, padding 0 8 0 10, gap 8. The app name 13 / 600
  fills it; "Show less" is a bare text button 13 white 72%; Clear (that app) is 21
  square. Then its cards, without the app line, and 13 under the group.
- Order: critical first, then the newest. A click acts as on the toast. Clear all empties
  the list. Empty: "No notifications" where the cards would be.

**Motion.** "The newest on top, the others slide down in 160 ms". No other motion is
drawn or named.

### 1.4 Colours: tokens and new values

| Mockup value | Where | Existing token |
|---|---|---|
| #15191C at 62%, blur 55, saturation 135% | the toast glass, the list panel | glass tint (2026-12-15), Medium blur |
| white 92% | text | text |
| white 72% | app name, body, progress line, "Show less" and "Clear all" | glassed secondary |
| white 55% | time, count line, app name in the list, "6 new", the player | glassed tertiary ("notification times") |
| white 62% | the screenshot card's third line | secondary |
| white 8% | buttons, the system plate, list cards, Cancel, the control under the pointer | overlay pressed (8%) |
| white 12% | close and expand buttons, Clear, the bar's track | overlay 12% |
| white 14% | the line around pictures | the dock menu's 14% edge (outline focused 14%) |
| white 6% | the screenshot card's picture backdrop, the list pile's first edge | the dock menu's 6% backdrop |
| white 85% | 13 to 21 glyphs on glass | screenshot tool, glyphs on dark glass |
| white 96% | the media controls | lock screen controls (96%) |
| white 10% | the More menu's inner line; the top highlight | the popover hairline; GLASS_HIGHLIGHT |
| white 8% / black 8% | the inner and outer lines | GLASS_EDGE / PANELS outer edge |
| #5EC4BE / #0B1F1E | Reply, Send, the bar fill, the field line | accent / text on accent fill |
| #F2879B | the critical glyph | danger (light #B4233F) |
| #262C31 | the More menu | popover (light #FFFFFF, PROPOSAL) |
| 0 1 2 black 20% + 0 21 55 black 25% | the toast's shadows | glass panel shadows (not drawn anywhere yet) |
| 0 1 2 black 25% + 0 13 34 black 45% | the More menu's shadow | **new** (menus draw no shadow yet) |
| **new:** tint at 48% and at 34% | the screen pile's two edges | none |
| **new:** white 4% | the list pile's second edge | none (overlays are 5/8/12) |
| **new:** black 22% | the reply field's fill | none (the media track is white 22%) |
| **new:** 1.5 px accent line | the reply field | the focus ring is 2 px |
| **new:** radius 6 | 21 px close, expand, Clear and Cancel buttons | today 5 (the window bar's hover square); the screenshot tool's size chip already uses 6 |
| **new:** 160 ms | the stack sliding down | the Motion ramp has 144 (appear and go) and 233 (travel) |
| **new:** line height 17.55 (13 at 1.35) | every text line | the screenshot card rounds it to 18 (PROPOSAL: 18) |

The light appearance is not drawn. PROPOSAL: the light glass of "Glass, changed" (tint
#E8ECF1 at 62%, text #1B2126, secondary #1B2126 at 80%, fills white 34/20/46%) and the
osd light edge (inner white 38%, highlight white 55%). The tertiary for times would be
the light muted text. The danger glyph is #B4233F. The list cards and buttons would use
the light glass fills. All of this is to be checked by eye; it is not the owner's.

## 2. Compared with what is built

Built today (B4a and B4b, the screenshot card from mockup 56, the drive notices):
- **Banners** (banner.rs):
  - layout: 377 wide, padding 13, radius 21, the glass; a header row 21 high with the
    icon 21, app name and time 13/400 secondary, and a close button 21 (radius 5, glyph
    15) always shown;
  - text: 8 to the summary at 13/600 (one line), the body in 2 lines at the primary
    colour, lines 21 apart; actions 8 below, 34 high, 8 apart, at most 3, with "Open"
    for the default action;
  - placement: one top-layer surface per banner, 13 from the top and the right, 8
    apart; Manrope; no motion; no shadows.
- **The Center** (mod.rs):
  - 5 s (an app's own time as given; 0 and critical never expire); 3 shown, the rest
    wait their turn (oldest first);
  - 89 kept, 13 a second per sender, 3 actions; image-data checked, at most 1024 square,
    kept at most 89 square;
  - hover stops the time and leaving gives the full time again; Do not disturb keeps
    everything but critical; per-app rules (Banner, Panel, Off); transient and resident;
    ActivationToken before ActionInvoked.
  - Capabilities: `body`, `actions`, `icon-static`, `persistence`.
- **The list** (popover.rs, B4b): the agenda card's place, radius 13, fill 8%, padding
  8 13; a header with "Notifications" 13/600 and "Clear all" (filled); rows 55 with icon
  21, summary and one body line, time, close 21; 3 to a page with Previous and Next.
- **The lock screen cards**: per app a count only, never the text; their own glass (50%,
  blur 34, 140%, edge 14%), 377 x 55 radius 17.
- **The screenshot card** (screenshot_tool.rs): mockup 56, matches K14. When nothing
  was saved: the shared banner with the picture fitted in 89 x 89.
- **Drive notices** (drive_notes.rs): the shared banner, app "Files", the summary the
  drive's label, the body "A drive was connected", Open (default) and Eject.

| Kind | Today | Status |
|---|---|---|
| K1 frame (icon 34 column, app line with time, title 2 lines, body 72% 3 lines, 18 lines, DM Sans) | header row with icon 21, Manrope, lines 21, 1+2 lines | **changes** |
| Toast edge with shadows (K30) | glass with inner edge and highlight; no shadows | **changes** (shadows are new to Sash) |
| Stack 21 / 13, newest on top, 3 | 13 / 8, newest on top, 3 | **changes** (constants) |
| A fourth sends the oldest to the list | a fourth waits for a free slot | **changes** (behaviour) |
| Slide down 160 ms | no motion | **new** (needs the compositor or one surface) |
| K2 Close and expand only under the pointer | Close always shown | **changes** (hidden control: section 3) |
| K3, K4 title alone or with a line | yes (layout differs) | changes (looks) |
| K5 body 3 lines | 2 lines | **changes** (rule) |
| K6 opened, 8 lines | none | **new** |
| K7 title 2 lines | 1 line | **changes** |
| K8 to K10 buttons sharing the width | yes; label 13/400, padding 13 | changes (13/500, no padding) |
| Default action as a click on the toast | an "Open" button | **changes** (rule: section 3) |
| K11 More menu past three | at most 3, the rest dropped | **new** (rule) |
| K9, K12 inline reply | none | **new** |
| K13 picture at the right, 55, app icon kept | image-data replaces the icon at 21 | **changes** |
| image-path | not read | **new** (rule) |
| K14 screenshot card | built (mockup 56) | **exists** (stack position changes to the toasts' place, already 21 / 21) |
| K15 progress bar, Cancel, no countdown | none | **new** |
| K16 finished: replaced in place, 5 s | replace in place exists; its time restarts | exists, small change |
| K17 failed, waits in the list | an expired banner goes to the list | exists |
| K18 to K21 Now playing toast | none (the media card is in quick settings and the lock screen) | **new** |
| K22 system notice with a plate glyph (drive) | the banner with the Files icon, app "Files" | **changes** (app line "Devices", body "1.4 TB free" needs the size) |
| K23 low: no sound, not counted as new | low is treated as normal | **new** (only matters with sounds and counts) |
| K24 critical: rose glyph, Close always, never expires | never expires, passes DND | changes (looks) |
| Critical over a full-screen window | top layer: under full screen, never seen | **new** (overlay layer) |
| Toasts wait while full screen | they run out unseen under it | **new** |
| K25 pile on the screen | none (each its own banner) | **new** |
| K26 summary after Do not disturb | nothing when DND ends | **new** |
| Relative time words ("now", "2 min ago") | the clock time | **changes** |
| Sounds (K22, "Play a sound") | none (no sound player anywhere in Sash) | **new** (setting, dependency) |
| Duration "the time set in Settings" | fixed 5 s (Settings shows it read-only) | **new** (setting) |
| An app's time clamped to 2 to 30 s | honoured as given | **changes** |
| Body markup b, i, u, links | shown as sent, no parser | **new** (rule) |
| K28 list: popover-style cards, scroll, critical first, piles | rows 55, 3 to a page, newest first | **changes** |
| K29 a group opened in the list | none | **new** |
| List header 17/600 with "N new", bare Clear all | 13/600, filled Clear all | changes |
| Lock screen cards | count per app | **unchanged** (the mockup draws none; low would not count) |
| Settings > Notifications | DND, lock line, Toasts read-only, per-app rules | changes if the duration and sound settings come |

## 3. Behaviour beyond looks

For each item: what spec 1.3 supports, what Sash would need, and whether it touches an
owner's rule. **CONFLICT** marks a CLAUDE.md rule that would have to change.

1. **Progress bars (K15, K16).**
   - Spec: nothing. The `value` hint (int 0 to 100) is a dunst/notify-osd extension.
     Apps that use it: GNOME's and KDE's file managers do not; some scripts and
     Electron apps do. KDE's own jobs use a separate interface
     (org.kde.JobViewServer), not notifications.
   - Sash: read `value` (clamped 0 to 100) into the note, draw the bar, and give no
     timeout while a value is present. A replacement without `value` ends it; it then
     acts like any other (5 s).
   - "Cancel" is a Sash convention: an action keyed `cancel` becomes the 21 px button by
     the bar, not a button in the row. The line under the bar is the body, one line
     (PROPOSAL; splitting it into two parts would need a separator convention, so not
     proposed).
   - The examples come from Files' copy jobs, and Files sends no notifications today
     (optional, section 6).
   - Rules: none, but a progress note that never ends stays shown forever. PROPOSAL: a
     note whose `value` has not changed for 89 s gets its normal time.
2. **Inline reply (K9, K12).**
   - Spec: nothing. KDE Plasma's extension: the capability `inline-reply`; an action
     keyed `inline-reply` (its label is the button's); the signal
     `NotificationReplied(u id, s text)`; the hints `x-kde-reply-placeholder-text` and
     `x-kde-reply-submit-button-text`. Used by KDE Connect, some Qt apps, Telegram
     Desktop and others that detect Plasma.
   - Sash:
     - advertise the capability; send the reply to the sender only (as every signal
       today), with no ActivationToken (a reply raises no window);
     - the field is a sash-ui text field in the toast, so **the banner must take the
       keyboard while replying** (keyboard interactivity on_demand, given on the press
       on Reply and taken back on send, Esc or a press elsewhere);
     - the reply is the user's text: never logged or recorded, never kept after sending,
       capped (PROPOSAL 1024 bytes);
     - the screen reader's secure-input rule does not apply (not a password).
   - **CONFLICT:** "a banner never takes the keyboard" (docs/notifications-investigation.md
     section 5, as built). That is not in CLAUDE.md, but the as-built surface is
     `Keyboard::None`. An owner decision.
3. **More than three actions (K11).**
   - Spec: any number.
   - Sash: show the first two and "More"; the menu holds the rest, the dock menus'
     style, in the toast's surface or its popup.
   - **CONFLICT:** "3 actions" (CLAUDE.md, Notifications constants) and "at most 3 shown
     as buttons". PROPOSAL: keep at most 3 in the row and allow up to 8 in all (a
     constant), each label still 64 bytes.
4. **The default action as a click on the toast.**
   - Spec: "default" is the click on the notification itself.
   - Sash today: an "Open" button (owner-confirmed after B4a: "no hidden controls").
   - The mockup: "A click on it does what the app calls its default ... and closes the
     toast". No Open button is drawn.
   - **CONFLICT:** the confirmed "an 'Open' button for the default action", and the UX
     rule "No hidden controls". Options: keep Open as a button (no change); or the
     click and an Open button both (the mockup's Calendar shows Open only because the
     app sent it); or the click only, as the mockup draws.
5. **Close and expand only under the pointer (K2).**
   - The time gives way to them on hover. A banner has no keyboard, so a keyboard user
     reaches a note only through the list (as today).
   - **CONFLICT:** "No hidden controls" (CLAUDE.md, UI). Critical keeps Close shown.
     Options: as drawn; or Close always shown in the time's place, with the time moving
     left of it.
6. **Grouping by app (K25, K28, K29).**
   - Spec: nothing. The key: the desktop-entry hint, else the app name (the per-app
     rule's key, `Note::entry`, already exists).
   - Sash:
     - on the screen, a second shown note of the same app joins the first's toast: the
       newest is drawn, "N more from <app>" under it, two edges below. A click on a pile
       opens the list (the calendar popover) with that group open.
     - In the list, one card per app with more than one, opened in place by a click
       ("Show less" closes it).
     - The pile counts as one of the three. Expiry: each note keeps its own time; the
       pile goes when its newest's time is up (PROPOSAL).
   - Rules: "at most 3 shown" holds (a pile is one); the 89 kept are unchanged.
7. **Expand and collapse (K6).** Spec: nothing (it is the server's). Sash: the chevron
   opens up to 8 body lines and the toasts below move down. The wrap in sash-text exists
   (greedy, N lines). **CONFLICT:** "The body has at most two lines" (CLAUDE.md,
   Notifications). The mockup has 3 shut and 8 opened, and a title of 2.
8. **Hover pausing expiry.** Exists. The mockup's "stays 5 more seconds" after a press on
   a control matches the hover rule (leaving gives the full time). No conflict.
9. **Swipe or drag to dismiss.** Not in the mockup. Not proposed.
10. **The history centre.**
    - The list is memory only (89 kept, gone when the shell exits). The mockup implies
      no persistence ("waits here"; Clear all).
    - **No conflict, as long as it stays in memory:** a list kept across logins would
      break "never written to disk". Not proposed.
11. **Counts ("6 new").**
    - A note counts as new from its arrival until the list has been shown once after it
      (PROPOSAL); low notes never count (K23).
    - The lock screen's "N new" could follow the same rule: low not counted (PROPOSAL; it
      shows counts only, so "never the text" holds).
12. **Timestamps.** Toasts: "now" under a minute, "N min ago" under an hour, then the
    time of day (PROPOSAL past the hour). The list: the time of day (24-hour setting).
    A shown toast redraws once a minute while it shows. Uses the arrival time only.
13. **App icons and pictures.**
    - Icon 34 by the "Icons everywhere" resolver (desktop-entry, then app_icon names), as
      today but larger.
    - The picture (image-data, image-path) sits at the right at 55 and no longer takes
      the icon's place.
    - **CONFLICT:** "image-data kept at most 89 x 89": a 55 picture at scale 2 needs 110.
      PROPOSAL: kept at most 144 x 144 (89 notes: at most 7.4 MB). Or 110.
    - **CONFLICT:** `image-path` (and app_icon paths or file:// URIs): CLAUDE.md
      Notifications says "never file paths or URIs". The mockup reads image-path.
      PROPOSAL if wanted: the "Icons everywhere" absolute-path checks, made stricter:
      - only file:// or an absolute path, .png or .jpg/.jpeg;
      - no "..", links resolved, a regular file;
      - owned by the user or root, inside the user's home, /tmp (where Electron writes
        them) or a root-owned data folder;
      - read once at Notify, capped like image-data (4 MiB of pixels, 1024 square);
      - never logged.
    - Apps that send only image-path: Firefox and Chromium send image-data; Discord and
      other Electron apps send image-data; notify-send -i with a path uses image-path or
      app_icon.
14. **Body markup (K-table "body").**
    - Spec: `body-markup` allows `<b>`, `<i>`, `<u>`, `<a href>` and `<img>`; with the
      capability, servers must strip what they do not support. `body-hyperlinks` makes
      `<a>` clickable.
    - Sash would need:
      - a small, capped tag parser (no entities beyond the five XML ones; unknown tags
        dropped; `<img>` dropped);
      - styled runs in sash-text (bold exists as weight 600; italic needs an italic
        font file bundled, since neither bundled face has one; underline is a line
        under the run);
      - for links, a click target that opens the URL with the default browser.
    - **CONFLICT:** "no markup is parsed (the text shows as sent)" (CLAUDE.md,
      Notifications).
    - Links are a trust question of their own: a link from any session process, one
      click from opening. PROPOSAL if wanted: bold, italic and underline only, links
      shown as plain text (no `body-hyperlinks`).
    - Note: without `body-markup`, apps such as Thunderbird and Evolution send plain
      text; with it, a mistakenly parsed `<` in plain text would vanish. Today's
      behaviour is the spec's for servers without the capability.
15. **Sounds (K22, K23; "Play a sound").**
    - Spec: the capability `sound`; the hints `sound-file` (a path), `sound-name` (a
      freedesktop sound-theme name) and `suppress-sound`; `category` names (for example
      `im.received`, `email.arrived`, `device.added`) suggest the sound.
    - Sash has no sound player. It would need:
      - playing a sound-theme file: freedesktop sound theme files are .oga, Ogg Vorbis.
        Options: /usr/bin/pw-play by absolute path (pipewire-bin in trixie, already how
        volume goes through wpctl), libcanberra (a C library and a crate), or a Rust Ogg
        decoder (lewton, a new crate);
      - the sound theme: sound-theme-freedesktop (trixie, about 0.5 MB) in the .deb's
        Depends;
      - a setting "Play a sound" and the per-app "Toast and sound" choice.
    - **CONFLICT:** `sound-file` is a path from a client ("never file paths"). PROPOSAL:
      ignore `sound-file`, honour `sound-name` (a name, looked up in the theme like an
      icon name) and `suppress-sound`; category picks the sound otherwise; low never
      plays.
    - **Needs the owner:** two new settings (closed list), a new program or crate, and a
      package.
16. **Urgency styling.**
    - Low: no sound, not counted.
    - Normal: as now.
    - Critical: never expires (exists), passes Do not disturb (exists), first in the list
      (new), Close always shown, the danger colour on the system glyph only. "Urgency
      changes how a toast behaves, not how it is dressed."
    - Critical over full screen: banners are on the top layer, which is under a
      full-screen window (CLAUDE.md, stacking), so a critical banner is never seen there
      today. Sash: a critical toast on the overlay layer while a full-screen window
      shows. Rules: the stacking order allows overlay surfaces from the shell; no
      conflict.
17. **Toasts wait while full screen.** The shell knows a window's full-screen state
    (sash_shell_v1 window states). Sash: while the banner monitor has a full-screen
    window that has the keyboard, normal and low toasts are held as waiting (their time
    not running) and shown after; critical shows on the overlay layer. No conflict.
18. **A fourth toast sends the oldest to the list.** Today a fourth waits (its time not
    started). The mockup's rule loses no note (it is kept in the list) and keeps the
    newest in sight. "At most 3 shown" holds. No conflict.
19. **Do not disturb summary (K26).**
    - When DND goes off, if anything arrived while it was on, one shell note: "N
      notifications came in", "From A, B and C." (at most three app names, PROPOSAL
      "and N others"), and "Show them", which opens the list.
    - App names are client text, shown, never logged.
    - Rules: "Do not disturb stays shell state" holds. DND is relayed as
      `notifications.dnd` (never stored). No conflict.
20. **Duration from Settings.**
    - The mockup: "5 seconds, the time set in Settings"; an app's own time clamped to 2
      to 30 s; 0 stays.
    - **CONFLICT:** "a banner stays 5 s" (CLAUDE.md constant), and a new setting on the
      closed list (PROPOSAL `notifications.duration`: 3, 5, 8, 13 s; default 5). The clamp
      is a change of the "expire" rule.
21. **Now playing (K18 to K21).**
    - Not the notification spec: MPRIS, the shell's existing media code (lock screen and
      quick settings).
    - Shown when a new `mpris:trackid` comes while a player plays: 5 s, no sound, never
      listed, one toast changed in place when the track changes again.
    - Not shown while the player's own window has the keyboard (the window list's focus
      and the player's DesktopEntry). It follows the player's per-app rule.
    - Controls act at once and restart the 5 s; a click elsewhere on it brings the player
      forward (MPRIS Raise, or the window by app id with a token).
    - Covers as the media card (`media.online` applies). Title and artist are client
      text, already shown by the media card.
    - "The app's own song toast is dropped when its title is the track": the shell would
      compare an incoming note's summary from the same app with the current title (in
      memory only).
    - **Needs the owner:** CLAUDE.md "The media card" puts MPRIS on the lock screen and
      quick settings only; a toast is a third place, and dropping an app's own
      notification is new.
22. **System notices (K22 to K24).**
    - The mockup shows Devices (the drive notice, which exists; "1.4 TB free" needs the
      free space after mounting), Bluetooth (a device connected: new, from the BlueZ code
      Settings and quick settings have) and Power (a battery at 5%: Sash reads no battery,
      CLAUDE.md "Power": "No battery").
    - Only the drive notice is in scope as a restyle. The other two are new features
      (optional, section 6).
23. **Capabilities the mockup lists.**
    - It lists `actions, body, body-markup, body-hyperlinks, icon-static, persistence,
      sound, inline-reply`. Today: `body, actions, icon-static, persistence`.
    - Each of `body-markup`, `body-hyperlinks`, `sound` and `inline-reply` comes only
      with its decision above. Advertising a capability Sash does not honour would
      mislead apps.
24. **The slide (160 ms).**
    - sash-wm animates no layer surface (as built), and each banner is its own surface,
      so a slide needs either:
      - a. sash-wm animating a layer surface's margin change (a compositor change, the
        Motion rules); or
      - b. one surface for the whole stack drawn by the shell with sash-ui's tween. That
        needs input regions (sash-ui has none) so the empty parts of the surface do not
        catch clicks.
    - 160 ms is not on the Motion ramp (PROPOSAL 144, "things that appear and go"; or 233,
      "things that travel").
25. **Shadows.**
    - No Sash surface draws shadows. A shadow 0 21 55 needs about 76 px of room below the
      card and 55 at the sides, inside the layer surface.
    - Without input regions, that room would take clicks meant for the window under it.
      Sash would need input regions in sash-ui (wl_surface.set_input_region; sash-wm
      already honours input regions for layer surfaces, CLAUDE.md M13b), and the blur
      region kept to the card's shape.
    - The same work would let the dock and the popovers draw the shadows design.md
      already specifies.
26. **Line widths with the scale.** "Every line is 1 px at 1x and grows with the display
    scale" (2 px at 2x). Window outlines are one physical pixel at every scale (Scale
    S1). The toast's lines would follow the mockup (sash-ui draws in logical units).
    No conflict, a note.

## 4. The design values

Written into docs/design.md as "NOTIFICATIONS (mockup 58)", PROPOSAL until accepted. It
supersedes the B4 and B4b PROPOSALS where they differ, once accepted.

## 5. Step plan

Each step ends with a report and a STOP. The standard checks are tools/check-all.sh, the
goldens and a fresh clone. No step starts without the owner's yes, and every step
assumes the decisions in section 6.

**N0, sash-ui and sash-text groundwork** (no visible change):
- input regions on sash-ui surfaces (set_input_region), and shadows in the canvas
  (blurred rounded rectangles, outside the shape only);
- 18 px line boxes for 13 at 1.35 where a style asks;
- styled runs (bold, italic, underline), only if markup is approved.
Tests:
- input-region tests in sash-wm's harness (a press on the shadow reaches the window
  below);
- shadow goldens at scales 1, 1.5 and 2 against the CPU reference;
- the six-layer edge golden on a flat dark and a flat bright backdrop (the mockup's 13x
  close-ups as references);
- mutation checks: a shadow drawn under the glass; the outer line inside the shape.

**N1, toasts restyled** (K1 to K10, K13, K14, K22 to K24, K27):
- the new frame, DM Sans, icon 34, the app line with relative time, title 2 lines, body
  3 lines;
- buttons 13/500 sharing the width; the picture at 55 on the right;
- system notices with a plate glyph (the drive notice as "Devices"), the danger glyph on
  critical;
- placement 21 / 21 / 13 and a fourth toast moving the oldest to the list;
- expand to 8 lines; Close per the decision; the default action per the decision;
- critical on the overlay layer and toasts waiting over full screen;
- the screenshot card in the same stack, the drive notice reworded.
Tests:
- goldens for every kind drawn (K1 to K10, K13, K14, K22 to K24, a critical, K2's
  pointer state), dark and light, at scales 1, 1.5 and 2, with made-up text;
- layout checks: no issues, every control named and reachable;
- fake-time tests: relative time changing at the minute, the fourth toast, waiting
  under full screen, critical over full screen;
- the image cap at the new size; truncation (2 title and 3 body lines, 8 opened) at
  every width;
- leak tests: markers in app name, summary, body, action labels and the
  desktop-entry hint never in logs, the recorder, outline screenshots or panic
  messages.

**N2, new behaviours** (K11, K12, K15 to K17, K25, K26), each only if approved:
- More with its menu (the action cap raised);
- inline reply (capability, NotificationReplied, the keyboard on demand);
- progress (`value`, Cancel, no countdown, the 89 s stall rule);
- piles on the screen;
- the DND summary;
- the duration setting and the app-time clamp;
- markup and image-path if approved; sounds if approved (its own sub-step: setting,
  program, package).
Tests:
- the stand-in bus (never the session bus): NotificationReplied to the sender only;
  `inline-reply` advertised only when built; `value` clamped; `cancel` mapped; actions
  past the cap;
- fake time: progress with no timeout, then 5 s after the last replacement; the pile's
  expiry; the DND summary's counts and names;
- the keyboard: Reply takes it, Esc and Enter give it back, a press elsewhere gives it
  back, never while locked;
- goldens for every new kind, dark and light, scales 1, 1.5, 2;
- leak tests: a marker typed in the reply field, in a markup body and in an image-path
  never logged or recorded;
- hostile input: deep or unclosed tags, 10 000 tags, a path with "..", a link, a FIFO
  or /dev path, a huge PNG behind image-path;
- the a11y check: the reply field has a role and a name, More's menu rows are named.

**N3, the list** (K28, K29):
- the calendar popover's list to the mockup: header 17/600 with "N new", bare Clear all,
  cards with icon 34, title and time, body 2 lines, app line, picture 34;
- critical first; piles and the opened group with Show less and Clear for an app;
- Clear on hover per the decision; scrolling inside the popover (a sash-ui scroll
  container) instead of pages;
- the "new" count rule; the lock screen not counting low notes.
Tests:
- goldens: empty, mixed, a pile, a group opened, a card under the pointer; dark and
  light, scales 1, 1.5, 2;
- keyboard: the group is one keyboard group, arrows inside, Enter opens a pile, Escape;
- fake-time counts;
- the leak test over the list.

**N4, Now playing** (K18 to K21), if approved:
- the toast from MPRIS track changes, the focused-player rule, controls, Raise, the
  duplicate-toast drop, the per-app rule.
Tests:
- the stand-in player on a private bus: a track change shows one toast, a quick skip
  changes it in place, pausing from it keeps it 5 s more, no toast while the player's
  window has focus, CanGoNext false hides Next, no cover shows the note plate;
- goldens for K18 to K21;
- leak tests with markers in title, artist and identity.

**N5 (optional, its own investigation): other senders.** Files' copy jobs sending
progress notes; Bluetooth connect notes; a battery (UPower: CLAUDE.md "Power" says no
battery).

Measurements at each step: the banner draw time at scales 1 and 2, the memory of 89 kept
notes with pictures at the new cap, and the frame time of the blur behind three toasts
with shadows at 5120x1440.

## 6. Decisions for the owner

Rule conflicts (CLAUDE.md would change):
1. **Body lines**: "at most two lines" becomes a title of 2, a body of 3, and 8 when
   opened (*proposed*: as the mockup).
2. **Actions**: "3 actions" becomes 3 in the row and up to 8 in all behind More
   (*proposed*), or stay at 3.
3. **The default action**: keep the confirmed "Open" button; the click on the toast as
   the mockup draws; or both (*proposed: both*, so nothing is hidden).
4. **Close and expand under the pointer only** (the UX rule "No hidden controls"): as
   drawn, or always shown (*proposed: Close always shown at the right of the app line,
   the time left of it; expand shown only when the text is cut*).
5. **Body markup**: keep "no markup is parsed" (*proposed*); or bold, italic and
   underline only; or those and links (a new trust question).
6. **image-path and file URIs**: keep "never file paths or URIs", or read them under
   checks like "Icons everywhere" (*proposed if pictures from paths are wanted*).
7. **The picture cap**: 89 x 89 becomes 144 x 144 (*proposed*) or 110 x 110.
8. **Duration**: "a banner stays 5 s" becomes a setting `notifications.duration` on the
   closed list (3, 5, 8, 13 s; default 5, PROPOSAL), and an app's own time is clamped to
   2 to 30 s (*proposed*: the clamp; the setting is optional).
9. **A banner never takes the keyboard**: allow it while replying (needed for inline
   reply).

Optional behaviours:

10. Inline reply (the KDE extension) — yes or no.
11. Progress bars (`value`, `cancel`) — yes or no; and the 89 s stall rule.
12. Piles on the screen and groups in the list — yes or no.
13. The summary after Do not disturb — yes or no.
14. Sounds: a "Play a sound" setting and "Toast and sound" per app; pw-play (pipewire-bin)
    or a crate; sound-theme-freedesktop; `sound-name` honoured, `sound-file` ignored —
    yes or no.
15. Now playing toasts (a third MPRIS place; dropping an app's own song toast) — yes or
    no.
16. The slide: (a) sash-wm animates layer-surface moves, or (b) one shell surface for the
    stack (needs input regions); and 144 or 233 ms instead of 160.
17. Shadows: build input regions and shadows in sash-ui (N0), which also gives the dock
    and popovers their specified shadows — yes or no; without them the toasts draw the
    three lines only.
18. Critical toasts over full screen (overlay layer) and normal toasts waiting while
    full screen — yes or no (*proposed: yes*).
19. The list: inside the calendar popover in the agenda's place as now, scrolling
    (*proposed*), or the popover given over to the list.
20. Fonts: DM Sans as the mockup and the screenshot card (*proposed*), or Manrope (the
    interface font).
21. Light appearance: the PROPOSAL values (section 1.4) to be checked by eye; the mockup
    has none.
22. New system notices (Bluetooth connected, battery) and Files sending its copy
    progress: later, each its own investigation (*proposed*).
