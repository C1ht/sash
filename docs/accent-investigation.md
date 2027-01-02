# Accent from your wallpaper, or any colour: investigation and proposal

The owner chose this on 2027-01-02: "Accent from your wallpaper, or any colour, adjusted so
text stays readable." The owner's answers are in section 7.

Nothing is built. Everything marked PROPOSAL needs the owner's yes. Line numbers are from commit
1c4345e. The numbers come from a small script outside the repository; no part of Sash was built
or run for this, and none of the owner's pictures were opened.

## Summary

- **Setting:** the key `accent` keeps its name and its eight values. It gets two more kinds of
  value: a colour (`#3A7BD5`) and "from the wallpaper" (`wallpaper:#3A7BD5`). No new key.
- **Readable:** the chosen colour is made lighter or darker, with its hue kept, until it lies
  between limits taken from today's presets. Tried on 140 608 colours: words on the accent are
  never under 6.28:1 (dark) and 5.49:1 (light).
- **Wallpaper:** sash-shell picks the colour while it decodes the picture, which it does anyway.
  sash-wm still never opens it. No new crate.
- **The hidden cost:** every theme today is one of 16 made when Sash is compiled. A colour outside
  those would silently get the wrong tokens on glass. That must change first (step 1).
- **Default:** teal, drawn exactly as today. All eight presets keep their exact values.
- **Found on the way:** in the light appearance, white words on seven of the eight presets are
  under 4.5:1 today (section 7, answer 3).

## 1. What exists

### The presets

- `enum Accent` has eight presets (`sash-theme/src/lib.rs:189`), teal the default. `color(mode)`
  (`:217`) gives the value. Only teal and blue have a light value of their own; the other six use
  their dark value in both.
- The words on the accent do not depend on the accent. They are one token an appearance:
  `on_accent`, #0B1F1E dark and #FFFFFF light. `accented` (`:432`) replaces the `accent` token and
  nothing else, so the accent tile (`accent_tile`) stays teal with every preset.
- Made from the accent when drawn: the Text Editor's marks and its selection at 35% (`:830`); the
  Terminal's cyan and selection (`:1159`); `Paint::AccentAt`, 12 to 60% (`sash-ui/src/tree.rs:156`).
- **All themes are fixed tables.** `with_accent` (`:452`) points into `Theme::ALL`, 2 x 8 themes.
  `placed`, `on_glass_page` and `glassed` (`:604`, `:678`, `:690`) look for the theme in that table
  and give back **the theme unchanged when it is not there**. A colour of your own would so lose the
  glass tokens on the dock, panels, menus and app windows, without an error.

### Who uses it

| Where | How | For a colour of your own |
|---|---|---|
| sash-wm | Keeps the setting (`settings.rs:110`, `:845`) and makes its theme from it (`state.rs:241`). Draws the accent only in the snap preview (`render.rs:417`). The debug outlines are always dark teal (`record/outline.rs:12`) | Parse it; the theme by value |
| sash-ui | `Theme { tokens: &'static .. }` (`theme.rs:65`, `with` at `:112`). Buttons, switches, sliders, the ring, the caret, badges all take `theme.accent()` | The theme by value |
| Ten places in nine apps | Each has the line `Accent::from_key(self.value("accent")).unwrap_or_default()`: calculator `app.rs:405`, calendar `:618`, files `:1742` and `chooser.rs:2686`, gallery `:1528`, settings `:1648`, software `:1032`, system-monitor `:1003`, terminal `:626`, text-editor `:475` | One shared function |
| sash-shell | `login_look::theme_of` and `accent_of` (`login_look.rs:281`, `:290`), used in `shell.rs:1800` | The same function |
| Lock screen | `LockScreen::set_accent` (`lockscreen.rs:912`), always the dark value; live while locked (`shell/lock.rs:762`) | The type changes |
| Login screen | The line `accent=` in the shared `look` file (`login_look.rs:49`), checked by `valid` (`:94`), drawn by `greeter/look.rs`. None, or one that is not valid: teal | `valid` takes the new values |
| Other apps | The portal's `accent-color` is three numbers (`portal.rs:125`): any colour works | Nothing |
| GTK theme | 16 installed themes, by name (`sash-theme/src/gtk.rs:77`, `:102`; `portal.rs:126`) | There is no theme for it: section 2 |
| Settings | The swatches (`appearance.rs:83`) and the theme cards' button (`:506`) | Section 2 |
| Fixed uses of a preset's value | Storage kinds (`storage.rs:35`), System monitor's graphs, calendar colours, code colours, the rating star | None: they are not the chosen accent |
| Icons | App icons have no accent (docs/design.md, line 99). The Sash icon theme has only window buttons | Nothing |

### The contrast maths

- In sash-theme: `luminance` (`:1495`), `over` (`:1508`), `contrast` (`:1523`), with the limits
  `TEXT_CONTRAST` 4.5 and `NON_TEXT_CONTRAST` 3.0. It is WCAG's formula.
- `on_brand` (`:1446`) does the opposite of what is needed here: it keeps an app's colour and
  chooses the words (white, #15191C or black). It is only for Software. Used for the accent, the
  words would change colour from one accent to the next, which no design has.
- Tests: `pairs()` checks the default accent only. `contrast_of_the_panel_tokens_is_reported`
  (`:2466`) checks every preset, but prints and does not fail. The lock screen's test checks every
  preset in its dark value. Other tests compare the presets with docs/design.md.

The presets today, by the same formula (words on the accent, then the accent on the page):

| | Dark words | Dark page | Light words | Light page |
|---|---|---|---|---|
| Teal | 8.23 | 7.73 | 6.05 | 6.05 |
| Blue | 7.08 | 6.64 | **4.02** | 4.02 |
| Purple | 6.28 | 5.89 | **2.72** | **2.72** |
| Pink | 7.09 | 6.66 | **2.41** | **2.41** |
| Amber | 8.74 | 8.21 | **1.95** | **1.95** |
| Green | 9.37 | 8.80 | **1.82** | **1.82** |
| Orange | 6.73 | 6.32 | **2.54** | **2.54** |
| Graphite | 10.87 | 10.21 | **1.57** | **1.57** |

Bold is under its limit (4.5 for words, 3 for the ring on the page). This is known: docs/design.md
says "light values not drawn yet", and the owner let the other accents stay as they are
(docs/components-investigation.md, answer 43).

### How the setting travels

1. Settings sends `set("accent", value)` on sash_settings_v1. Keys and values are short strings.
2. sash-wm checks who asks (`may_set`, `settings.rs:1801`) and the value (`Settings::set`), applies
   it, saves `~/.local/state/sash/settings`, and sends it to every program that is bound. The log
   has the key, never the value.
3. Each app makes its theme again. The shell also tells the portal and writes the `look` file.

Only Settings may set the accent. The shell may not (`SHELL_KEYS`), and a test holds that
(`sash-wm/src/tests/shell_protocol.rs:660`). Gallery may set only the wallpaper.

### The wallpaper

- `wallpaper` is one path for every display, or empty: then the default picture, a light and a dark
  one. The lock screen may have a picture of its own.
- sash-shell decodes it on a thread of its own (`shell.rs:2380`) with `sash_ui::wallpaper::load`:
  PNG, JPEG and SVG, at most 64 MiB, a side at most 16 384. The whole picture is decoded, then
  scaled and cut to the display's shape. Only the cut one is kept.
- Settings decodes small pictures for its tiles. sash-wm checks the path's form only.
- A missing or broken picture shows the gradient. The path is not logged.

### A colour picker

- sash-ui has none. It has a text field, a slider with its value (`controls::add_slider_value`),
  buttons, rows and radio buttons.
- Board 72 has "Colour choice", `add_swatches`, "for a fixed set of colours". Not built yet; it
  comes in step 7 of the component steps (25 round, where Settings draws 29 today).
- No board shows a colour field, a wheel, or a slider with colours in its track.

## 2. Proposal

### The value (PROPOSAL)

One key, `accent`, and a closed format:

| Value | Meaning |
|---|---|
| `teal`, `blue`, .. `graphite` | As today, the same exact colours |
| `#RRGGBB` | A colour of your own: exactly `#` and six digits, 0-9 and A-F, capitals only |
| `wallpaper:#RRGGBB` | From the wallpaper, and the colour last picked |
| `wallpaper` | From the wallpaper, no colour yet: drawn as teal |

- **The colour as chosen is kept**, not the adjusted one. Each program works out the dark and light
  values itself with the same function, so they agree, and a change of appearance needs no message.
- **One key, not two.** With a second key a program could see the new kind with the old colour. The
  `look` file would also need a second line.
- sash-wm checks the form with sash-theme's reader. It never needs the picture.
- Default: `teal`, as today.
- **Old values** all stay valid. Nothing is moved over.
- **Going back to an older Sash:** it ignores the line it cannot read, shows teal, and writes teal
  over it at the next change of any setting. An older login screen also shows teal.
- **During an update**, the running sash-wm is still the old one and refuses the new value. Settings
  must then say "Log out and in to use this" and not look as if nothing happened. Today it
  handles a refusal only for display modes (`sash-settings/src/app.rs:1909`).

### Making a colour readable (PROPOSAL)

WCAG contrast depends only on luminance (how light a colour is). So each appearance needs only a
lowest and a highest luminance:

| | Lowest | Highest | Why |
|---|---|---|---|
| Dark | Purple's, 0.336 | Graphite's, 0.618 | Never darker or lighter than a preset the owner approved. Words #0B1F1E stay readable, and a switch's white knob shows as well as with graphite |
| Light | The text's (#1B2126), 0.015 | 0.141 | 4.5:1 on #E5E9EC, the darkest plain surface. White words are then 5.49 or better |

The steps, for each appearance:

1. Is the luminance inside? Keep the colour exactly.
2. If not, turn it into **OKLab**. That is a colour space where lightness can change while the hue
   looks the same. It takes two small tables of numbers and a cube root.
3. Search for the lightness that just reaches the nearest limit, keeping the hue. Where sRGB cannot
   hold so strong a colour at that lightness, take only as much strength as needed.
4. Round to 8 bits **inside** the search, so the colour that is drawn is the one that was checked.

The words keep their tokens (#0B1F1E and #FFFFFF). Black, white and grey need no special case: they
have no hue to keep and stay grey.

It is about 60 lines in sash-theme, with `f64` from the standard library and no crate. It is not
`const`, so it runs when a setting arrives: about 4 microseconds for both values.

**Measured** over every colour in steps of 5 (52 x 52 x 52 = 140 608). Worst found:

| Pair | Limit | Dark | Light |
|---|---|---|---|
| Words on the accent | 4.5 | 6.28 | 5.49 |
| The accent on the page | 3 | 5.89 | 5.49 |
| .. on raised | 3 | 5.48 | 5.03 |
| .. on the focused bar | 3 | 6.50 | 4.50 |
| .. on the unfocused bar | 3 | 6.03 | 4.84 |
| .. on a dark card, and a menu in a window | 3 | 5.40, 5.19 | the page |
| .. on a menu's glass over a middling wallpaper | 3 | 4.98 | 3.87 |
| .. on a panel's glass over a middling wallpaper | 3 | 5.18 | 3.29 |
| .. on the dock's glass over a middling wallpaper | 3 | 4.56 | not measured |
| .. on a row that is pointed at (8%) | 3 | 4.68 | 4.73 |
| .. on a chosen row (12%) | 3 | 4.04 | 4.32 |
| The accent as words on its own 22% (Update in Software, initials) | 4.5 | **4.00** | **3.65** |
| Text on a selection (35%) | 4.5 | 5.81 | 6.97 |

- The accent is also small text in a few places ("All processes", "See all", today in the
  calendar). On every plain surface it reaches 4.5 too.
- The bold pair is under 4.5 with presets today as well: purple 4.06, orange 4.33, blue 4.43 and
  pink 4.48 in dark; teal 4.35 and blue 3.01 in light, and the other six between 1.4 and 2.3. It is
  reported here, not solved.
- Over a white or black wallpaper, glass promises no more than it does today.

**How far colours move** (OKLab lightness goes from 0 to 1):

| | Dark | Light |
|---|---|---|
| Not changed at all | 25.4% | 26.4% |
| Lightness moved: median, 95 of 100, most | 0.07, 0.35, 0.70 | 0.11, 0.38, 0.48 |
| Hue moved: median, most | 0.1, 2.4 degrees | 0.1, 2.3 degrees |
| Strength lost: median, 95 of 100, most | 0%, 29%, 50% | 0%, 37%, 47% |

| Chosen | Dark | Light |
|---|---|---|
| Black #000000 | #9D9D9D | #212121 |
| White #FFFFFF | #CECECE | #686868 |
| Grey #808080 | #9D9D9D | #686868 |
| Red #FF0000 | #FF705E | #D40000 |
| Green #00FF00 | #00EF00 | #007A00 |
| Blue #0000FF | #6C9BFF | #0000FF (kept) |
| Yellow #FFFF00 | #D5D500 | #6D6C00 |
| Navy #000080 | #6C9BFF | #000080 (kept) |
| Brown #7A4A21 | #C79268 | #7A4A21 (kept) |

Navy and blue become the same in dark. That cannot be avoided: a dark navy is not readable there.
All eight presets' dark values come out unchanged, a good check of the limits.

**Tried and not chosen:** mixing with white or black. It is simpler and reaches the same contrast,
but the hue moves up to 22 degrees and half the colours lose over 15% of their strength, against
almost nothing here.

### Themes made while running (PROPOSAL)

`sash_ui::theme::Theme` holds the tokens **by value**, not a `&'static`. `placed`, `glassed` and
`on_glass_page` then work out the glass version with the functions that make the tables today. The
tables and the search in them go.

- The struct is about 30 small colours, roughly 250 bytes, already `Copy`. Most code reads
  `theme.tokens.accent` and does not change. Written-out `&'static` types are in six places:
  `sash-wm/src/state.rs:241`, `sash-files/src/app/view.rs:175`, `screenshot_tool.rs:250` and `:251`,
  `notifications/banner.rs:1010` and `:1190`.
- The other way, to leak a new theme for each colour, needs fewer changes. But memory then grows
  with each choice in programs that run for weeks. Not recommended.

### The colour from the wallpaper (PROPOSAL)

**Who and when.** sash-shell, on the thread that already decodes the picture, from the **whole**
picture before it is cut. So the colour does not depend on a display's size. It picks when the
picture changes, when the appearance changes a default picture, and once at start.

**How:**

1. Look at no more than 128 x 128 points, spread evenly. Skip see-through ones.
2. Turn each into OKLab. Leave out the nearly grey (strength under 0.04), the nearly black
   (lightness under 0.20) and the nearly white (over 0.97).
3. Put the rest in 36 groups by hue. Strong colours count more.
4. Take the best group with its two neighbours, and their average colour.
5. If that is under 2% of the points, the picture has **no clear colour**: use graphite's #C9CFD4.

Cost in the trial: 1 to 1.5 ms for 16 384 points, no second decode. An SVG is the exception: it is
drawn once more at a small size.

Tried on made-up pictures and on Sash's own two default pictures:

| Picture | Picked | Dark | Light |
|---|---|---|---|
| Sash's dark default | #256565 | #69A8A7 | #256565 |
| Sash's light default | #A1DDD8 | #9ED9D5 | #38726F |
| Half sky, half grass | #3C8328 | #66AE53 | #30771A |
| Dark blue night | #08103C | #889CD3 | #111D49 |
| Brown old photo | #A89070 | #B29979 | #7C6547 |
| Grey with 3% red | #C81E1E | #FF7062 | #C81E1E |
| Grey with 1% red; black; white; grey noise | none | graphite | graphite, made darker: #64696E |

Real photographs were not tried. The three limits (0.04, 2%, 36 groups) need a look at freely
licensed photographs in step 4.

**Who may set it.** The shell sends `wallpaper:#RRGGBB`. sash-wm takes it from the shell **only**
while the accent is already `wallpaper` or `wallpaper:..`. The shell can never turn the choice on
or off, and a colour that comes late cannot undo a preset chosen meanwhile. This check needs the
value and the state, which `may_set` does not see; brightness already has such a check of its own
(`settings.rs`, "Brightness").

**Privacy.** Neither the colour, the path nor anything about the picture is logged. Two places learn
one colour: apps, through the portal's `accent-color`, and the login screen, which already gets the
lock screen's picture.

### In Settings (PROPOSAL)

Appearance > "Accent colour", where it is today. The eight swatches stay. Under them two rows, since
more swatches would not fit the smallest window:

- **Match the wallpaper**, a switch. "The accent follows the picture on your desktop." Turning it
  off goes back to the preset or colour that was there before, while Settings is open; else teal.
- **Your own colour**, with a button "Choose". The row opens in place, as the computer's name does
  (`datetime.rs:209`): a field for the code (`#3A7BD5`), two sliders, **Hue** and **Strength**,
  a dot for the dark and one for the light value, then Use and Cancel. There is no slider for
  lightness, as the rule above decides it.
- If the colour is moved, a line says so: "Made lighter in dark so words stay readable."
- Nothing is sent while a slider moves, only on Use. Every app redraws on a change.
- "Enumerable values are pickers, never free text" still holds: 16 million colours are no list.

| From what exists | Needs a board from the owner first |
|---|---|
| The switch row, the field, two plain sliders, the dots (drawn as the swatches are), Use and Cancel | A square or wheel of colour, a slider with colours in its track, a dropper that takes a colour from the screen, a colour field as a part of sash-ui |

A plain hue slider shows a number and no colours; only the dots change. It works, but it is not
pretty. If the owner wants more, the board comes first.

### Other apps (PROPOSAL)

- `accent-color` gives the exact adjusted colour.
- The GTK theme is the nearest preset's: graphite when the colour is nearly grey, else the preset
  with the closest hue. Themes are installed files, and nothing is written to the user's folders.
  So a GTK app's buttons can be a little off.

## 3. Rules in CLAUDE.md this changes

Nothing there is edited now. If the owner agrees, these lines need an addition:

- "its values are exactly the tokens in docs/design.md" (M18b): but for an accent of your own, made
  by the rule in docs/design.md.
- "The settings list is closed. Do not add a setting without asking." The entry "accent" gets two
  more kinds of value.
- "generates Sash, Sash-dark and Sash-<accent>[-dark]" (GTK theme): a colour of your own gets the
  nearest one.
- The note in protocols/sash-settings-v1.xml on what the shell may change. Its wire format and
  version stay.

Kept as they are: "sash-wm never opens them"; the accent "always its dark value" on the lock and
login screens; "The accent never draws a window outline"; "a token is never changed to make a test
pass" (presets are not touched; only a colour the user gave is adjusted); `look` with "no paths or
names"; no new crate; sash-theme without dependencies.

docs/design.md needs the limits, the rule and the Settings rows before the code.

## 4. Edge cases

| Case | Answer |
|---|---|
| The picture is missing or broken | `wallpaper` with no colour: teal, as the gradient is teal too |
| A grey, black or white picture | Graphite |
| The wallpaper changes in Settings or Gallery | The picture shows, then the colour follows a moment later. Two steps, seen once |
| Another wallpaper while one is being decoded | Only the newest counts, as today |
| The file is replaced under the same name | Seen at the next login, as the picture itself is |
| Several displays | One wallpaper, one colour |
| Light and dark default pictures | Each gives its own colour when it shows. Both are teal today |
| The lock screen has its own picture | The accent still comes from the desktop's |
| Appearance changes with a picture of your own | The same colour, its other value. No new pick |
| The screen is locked | The lock screen's accent changes at once, as today |
| Your colour is red | It can look like "danger". The preset pink is exactly the danger colour in dark already. Allowed |
| A very strong green | Readable, but loud (#00EF00). Allowed: you chose it. From a wallpaper the average is calmer |
| The same code as a preset, `#007AFF` | Treated as your own: light becomes #0064D5. The preset blue stays #007AFF |
| The Terminal | Its cyan is the accent, as today. A red accent gives a red "cyan" |
| A bad value in the settings or `look` file | Ignored, teal |
| The accent tile (gradient, no picture) | Stays teal, as with every preset today |

**Changes to tests that exist:** `sash-shell/src/greeter/tests.rs:543` uses `accent=#FF0000` as an
example of a value that is *not* valid. It becomes valid, so that line needs another bad value, such
as `#ff0000` or `#F00`.

## 5. Steps

A report and a STOP after each. Each ends with fmt, clippy and the tests in all configurations.

**A1. Themes by value.** Nothing looks different.
Tests: for every preset, appearance and glass, the tokens equal today's tables (kept in the test
for this step); all pictures unchanged; the time to draw the dock and a full page before and after.

**A2. The rule.** docs/design.md first, then sash-theme: the reader of the value and the two limits,
taken from the tokens and not written as numbers. Nobody uses it yet.
Tests: a grid of colours with every pair of section 2 at its limit; black, white, greys, the six
pure colours; hue moves under 3 degrees; the same answer twice; a colour inside is not touched;
presets exact; the reader refuses `#F00`, small letters, spaces, `wallpaper:` and anything longer.

**A3. A colour of your own, everywhere.** sash-wm, the ten places in the apps, the shell, lock and
login screens, the portal, the nearest GTK theme, and the field with its sliders in Settings.
Tests: accepted and refused values; saved and read again; an old file; a refused value says so in
Settings; the `look` file; `live_look.rs` and the lock and login tests with a colour of one's own;
the keyboard and the screen reader's names in the new row; 480 wide; the login in the virtual
machine (`the_accent` in tools/vm/login.py), then the owner's try by hand, as the login rules say.

**A4. From the wallpaper.** The pick, the shell's permission, the switch.
Tests: made-up pictures with known colours in PNG, JPEG and SVG; no clear colour; missing and
broken; the same colour at two display sizes; an old pick that arrives late; the shell refused
while a preset is chosen; no second message when nothing changed; nothing logged; the time it adds
at login. A handful of freely licensed photographs for the owner to look at.

**A5, the light values of the presets** (section 7, answer 3), with pictures shown to the owner first.
A nicer picker is later, after a board (answer 4).

## 6. Size and risk

Estimates, not measured. Changed lines, tests included.

| Step | Size | Risk |
|---|---|---|
| A1 | About 300, in sash-theme, sash-ui and four other files | Medium: it touches every window, but the pictures in the tests show any change |
| A2 | About 300, sash-theme only | Low |
| A3 | About 700, in every app | Medium: it touches the login screen's file |
| A4 | About 500, mostly sash-shell | Medium: whether the picks please can only be judged by eye |

Each step can be taken back by itself. A1 and A2 change nothing on the screen. Stopping after A3
leaves a whole feature.

## 7. The owner's answers (2027-01-02)

1. **The shell updates the colour** by itself, only while "Match the wallpaper" is on: yes.
2. **A picture with no clear colour** gives graphite: yes.
3. **The pale presets in light** get values by the same rule (blue #0064D5, purple #7455BF, pink
   #AB485E, amber #8B6100, green #197834, orange #AE4A1E, graphite #64696E are the PROPOSAL): yes,
   as a step of its own, with pictures shown to the owner first.
4. **The picker** is the plain one now, a code field and two sliders: yes. A nicer one needs a
   board first.
5. **GTK apps** get the nearest preset's theme: yes.

Not asked one by one, still PROPOSAL: the one key `accent` with `#RRGGBB` and
`wallpaper:#RRGGBB` beside the eight names, and the limits (in dark, never darker than purple or
lighter than graphite; in light, 4.5:1 on the window bar and never darker than the text).

Order: window gaps and corners first (docs/window-gaps-investigation.md), then this.

Still open from before, not decided here: **the default accent.** Board 70 says "Blue is the default
and teal is the last one"; the code, docs/design.md and CLAUDE.md (M18b) say teal. The owner has been
asked (docs/components-investigation.md, section 6) and has not answered. This plan works with
either.

## 8. Not checked

- Real photographs, and how the picked colours look on a screen.
- The time to decode a large picture, and drawing with themes by value: step 1 and step 4 measure.
- How libadwaita and Qt apps round or use the portal's colour.
- Contrast on the lock screen's glass over the user's own picture. Any accent lies between two
  presets there, so it is no worse than purple or graphite.
