<!-- SPDX-License-Identifier: Apache-2.0 -->
# Terminal: investigation and plan (2026-12-26)

Written before anything was built; the owner approved the plan the same day. What is built is in
docs/plan.md ("Terminal, step 1").

How to read the claims: **[measured]** was run for this report (raw output at the end);
**[read]** comes from published source, documentation or Sash's own code (tree 5f23930);
**[guess]** is an estimate or general knowledge that was not checked here.

Design: `91-terminal.dc.html`. Measurements: Ryzen 7 7700X, kernel 7.3.9, governor `powersave`,
under the shared build lock, so no other agent's build ran; the desktop was in use (load average
11 at the start, falling from the tests before it, then 3 to 5).

## In short

- **Engine:** `alacritty_terminal` 0.26.0, using its screen, history and parser only. Its process
  handling and event loop are not used. It has faults we must guard against (below).
- **Speed:** drawing on the CPU is good enough, but not through sash-ui's present way of drawing
  text. It needs a store of ready-made letters. A full 5120x1440 window that changes everywhere
  does not reach 240 pictures a second, nor does a half screen at scale 2; ordinary windows and
  partial changes do.
- **Order:** six steps. The first is a plain, good terminal in one window.

## 1. The engine

### Candidates

| | alacritty_terminal | vte + our own grid | vt100 | libghostty-vt | wezterm-term |
|---|---|---|---|---|---|
| Version, date | 0.26.0, 2026-04-06 | 0.15.0, 2025-02-02 | 0.18.1, 2026-10-19 | `libghostty-vt` 0.2.2 (2026-09-28); `ghostty-vt` 0.9.0 (2026-11-14) | not on crates.io; only a fork, `tattoy-wezterm-term` 0.1.0-fork.5 (2025-07-11) |
| Licence | Apache-2.0 | Apache-2.0 or MIT | MIT | MIT or Apache-2.0; Apache-2.0 | MIT |
| Least Rust (ours: 1.99.1) | 1.85 | 1.62.1 | 1.85 | 1.90; 1.96 | not stated |
| Crates not in Sash today | 8, and a second base64 | 1 | 2 | the wrapper, and Ghostty's Zig source | over 100 |
| Rewrap on resize | yes | we write it | no | yes | yes |
| Wide characters | yes | we write it | yes | yes | yes |
| Links (OSC 8) | yes | parsed; we keep them | not found | yes | yes |
| Mouse modes, bracketed paste, other screen | yes | parsed; we keep them | yes | yes | yes |
| Cursor shapes | yes | parsed | not found | yes | yes |
| Kitty keyboard | the state; we write the key codes | same | not found | yes, codes too | yes |
| Synchronized updates | yes (150 ms, 2 MiB) | the parser part | not found | yes | yes |
| Clipboard (OSC 52) | as events, so we can ask | parsed | callback | yes | yes |
| Folder and command marks (OSC 7, 133) | **no** | **no**, but we see the bytes | no | yes | yes |
| With calloop | yes: `advance(bytes)` | yes | yes | yes | yes |
| Upkeep | active (last change 2026-12-20) | active, slow releases | active | very active | upstream active, the fork not |

All [read], from the published crates, crates.io and GitHub, except the crate counts, which are
[measured] with `cargo tree` against the worktree's Cargo.lock. `cargo deny` with our deny.toml
says "bans ok, licenses ok, sources ok" for alacritty_terminal [measured]. The RustSec database
has no entry for alacritty_terminal, vte, signal-hook, rustix-openpty or home [read].

New crates for alacritty_terminal: alacritty_terminal, vte, parking_lot, parking_lot_core,
lock_api, signal-hook, rustix-openpty and home (8), and base64 0.22 beside our 0.23.

### Is the suggestion right? Mostly

**For it:** rewrap, selection, history and search are the hard part and are done. It has been in
use for years. It takes bytes from us, so it fits calloop with no thread of its own. Without its
default features it does not need serde.

**Against it, each needing work of ours:**

1. **It ignores OSC 7 and OSC 133** [read]. The command strip, "Copy the whole output", moving
   between commands and "finished" notices all need them. A small splitter in front of the parser
   takes them out. Built in the probe and tested with input cut at random places: 500 of 500
   marks stayed at the right text through rewraps to 60 and 23 columns. At 7 columns the oldest
   were gone because the text itself had passed the 10 000 line limit [measured]. The marks use a
   flag bit the crate leaves free, so its version must be pinned exactly.
2. **Faults in 0.26.0, fixed only in the unreleased 0.26.1** [read: its git log]:
   - Scrolling a region while looking back leaves an impossible scroll position. Reproduced: 100
     lines back in a history of 7 [measured]. Upstream calls it a crash. Asking the engine to scroll by
     0 after each read puts the position right again [measured].
   - Combining accents on one letter have no limit: 64 MB of them took 135 MB [measured].
   - Search can loop for ever on a cut wide character.
   - An unfinished title has no limit either (a parser matter, not listed as fixed): 64 MB took
     68 MB; through our splitter's cap, 1 MB [measured].
3. **It writes what programs print to the `log` crate** at debug and trace level [read]. The
   Terminal must never install a logger.
4. **Its process part is not fit for us** [read]: it hands on the whole environment, and calls
   `process::exit` when a resize fails. We write our own (section 5).
5. **It does not join emoji sequences:** a family of three shows as three people [measured].

**vte with our own grid** is the clean second choice: one new crate and full control. The cost is
rewrap, selection, search, modes and history, about 8 000 to 9 000 lines in alacritty's version
[read]. That is the riskiest code in a terminal, and we would be debugging it for months [guess].

**vt100** does not rewrap, which the design requires. It is also slower, down to 13 MiB/s at full
width against 76 [measured].

**libghostty-vt** is the best on features: marks, key codes and password hints are built in. But
building it needs Zig 0.17, which is in neither trixie, forky nor sid [read], and it fetches source
during the build. That breaks "everything must build with what trixie ships". Look again when
Debian packages it.

**wezterm-term** brings over 100 crates, picture decoders for AV1 and TIFF among them, from a fork.

**Recommendation: alacritty_terminal, pinned, default features off, behind a module of our own** so
that vte or libghostty could replace it. Move to 0.26.1 when it is out. Until then: the splitter
caps, a limit on accents, the scroll position corrected after each read, and our own search.

## 2. Speed

### Drawing [measured]

Text area only, one thread unless said, microseconds, at scale 1. "Typical" is coloured build
output. "Dense" is a letter and background colour in nearly every cell, the worst a program does.
At 240 Hz a picture has 4 170.

| | 100x30 | 316x81 (2560x1440) | 636x81 (5120x1440) |
|---|---|---|---|
| | p50 / p95 / p99 | p50 / p95 / p99 | p50 / p95 / p99 |
| One line changed, typical | 7 / 13 / 14 | 8 / 18 / 19 | 25 / 51 / 61 |
| One line changed, dense | 17 / 18 / 21 | 62 / 80 / 86 | 129 / 149 / 154 |
| Three lines changed, dense | 52 / 56 / 59 | 177 / 190 / 211 | 360 / 385 / 409 |
| Everything, typical | 210 / 238 / 309 | 736 / 750 / 796 | 2 085 / 2 348 / 2 491 |
| Everything, dense | 516 / 533 / 545 | 4 562 / 5 306 / 5 596 | 10 420 / 10 584 / 10 839 |
| Everything, dense, 4 threads | 162 / 180 / 218 | 1 327 / 1 590 / 1 636 | 2 903 / 3 232 / 3 393 |
| Scrolled 1 line by copying, dense | 41 / 47 / 54 | 870 / 1 108 / 1 223 | 4 440 / 4 863 / 5 035 |
| **As sash-text draws today**, typical | 1 631 / 1 783 / 1 812 | 5 599 / 5 651 / 5 676 | 7 125 / 7 433 / 7 450 |
| **As sash-text draws today**, dense | 3 084 / 3 211 / 3 280 | 27 336 / 27 621 / 27 666 | 55 493 / 62 434 / 65 134 |

A 2560x1440 window at higher scales, everything, dense, one thread: 9 299 / 9 514 / 10 242 at 1.5
and 15 563 / 15 828 / 15 883 at 2. One changed line stays under 0.25 ms at every scale.

The "today" rows ran 40 times, the others 400, so their p99 is simply the slowest run. The probe's
drawing has no hand tuning. Its letters come from sash-text itself.

### Handing the picture to the compositor

From docs/plan.md (M17 E1), measured earlier, not again: a full 5120x1440 surface p50 3.7, p95 5.3,
p99 5.4 ms; a 5120x64 strip p50 0.23, p95 0.32 ms. In proportion to area, a full 2560x1440 is about
1.9 and 2.7 ms, and 826x570 about 0.25 ms [guess]. This runs in sash-wm, so it delays every window.

### Reading output [measured]

- 76 MiB/s for plain and Unicode text, about 120 coloured, about 200 for full-screen programs. Our
  splitter costs at most 6%.
- From a real program through a real PTY: 68 to 70 MiB/s. A read returns 4 to 6.5 KB.
- Rewrapping 10 000 lines while an edge is dragged: p50 0.2 to 0.7 ms, p99 at most 1.3 ms.

### Memory for 10 000 lines [measured]

| Columns | Added memory | One picture (scale 1) |
|---|---|---|
| 100 | 25 to 28 MB | 1.8 MB |
| 316 | 78 to 81 MB | 14 MB |
| 636 | 156 to 159 MB | 29 MB |

That is per shell, so ten full-width tabs with full histories would be about 1.6 GB. A window keeps
two or three pictures. Letters take 67 KB at scale 1 and 259 KB at scale 2.

### Verdict

**Yes, CPU drawing is good enough.** Typing, prompts and ordinary output take well under 0.5 ms to
draw at any size. An ordinary window can change completely in every picture at 240 Hz.

**The limit** (and the same for a 2560x1440 tile at scale 2, which has as many pixels): a 5120x1440 window that changes everywhere needs about 3 ms of drawing (4 threads)
and 3.7 ms of handing over. It would show roughly 120 a second [guess], and slow other windows while
it does. A GPU path would fix this but costs about 47 ms at start and 20 MB per process
(docs/gpu-drawing-investigation.md), so it is not worth it now.

**What must be built for this to hold:**

1. A store of ready-made letters in sash-text. Without it a dense half screen takes 27 ms.
2. Redraw only lines that changed, by comparing with what each buffer last showed. The engine marks
   everything as changed on any scroll.
3. Several threads for large areas.
4. Read for at most about 2 ms between pictures, so typing and Ctrl+C stay quick in a flood.
5. A cap of about 120 pictures a second when most of a very large window changes.

**Do not start with scrolling by copying.** It was the expected answer, but at full width copying
(4.4 ms) is slower than redrawing typical text (2.1 ms), because memory is the bottleneck. It only
helps dense text at half-screen size, where threads do as much.

sash-ui also joins more than 8 changed areas into one; changed lines should be merged into runs first.

## 3. Everything in the design

"App" is new code in the Terminal. "Other" is a change in sash-wm, the shell, a protocol or a library.

| Item | Exists | App | Other |
|---|---|---|---|
| Sash's bar, tabs, + and ... | window bar, tabs, menus | contents | glyphs beside a tab's name, if missing |
| One sheet of glass, 90% | blur | its tint | **sash-wm** draws its own glass tint behind the bar, so bar and text would differ. A tint chosen by the app needs a protocol addition |
| Letters, palette, cursor | JetBrains Mono, slanted text | grid drawing | sash-text: single-letter pictures |
| Keyboard | text, some shortcuts | key codes | **sash-ui**: missing F keys, Insert, Alt+letter, most Ctrl keys, keypad, key release |
| Mouse for programs | left press, wheel | mouse codes | **sash-ui**: middle and right release |
| Search, selecting, menu | fields, menus, clipboard | yes | none |
| Paste question | dialogs | yes | none |
| Paths and links | app lookup | finding them, tooltip | none for a web link |
| Open at a line in Text Editor | `sash_text_editor_v1.open(path)`, shell and Files only | yes | **protocol**: a line, and the Terminal allowed |
| Open this folder in Files | `sash_files_v1.open`, shell only | yes | **protocol**: the Terminal allowed |
| Drop a file | drops in sash-ui | quoting | none |
| Command strip, copy output, previous and next command | none | yes | the shell script |
| Text size bubble, "Back to the bottom" | drawing | yes | none |
| Splits | none | yes | none |
| Tab dragged out to a window | Files hands over a folder | see below | none, with the way below |
| Drop-down terminal | none | yes | **sash-wm**: a key, a window kind, the slide |
| Notice when a command finishes | shell's notifications | yes | the shell script |
| Attention in the dock (bell) | attention, by a refused activation | yes | a clean request is better |
| Administrator | none | yes | glyph colours in the bar, below |
| Another computer | none | yes | none |
| Password | `set_secure_input` | yes | none |
| Asking before the clipboard is read | dialogs | yes | none |
| Screen reader | AccessKit in sash-ui (A1), Orca keys (A2) | exposing the grid | a text role for many lines; belongs with step A4 |
| Settings window | widgets | yes | where they are kept, section 6 |
| Started as a Sash app | the fixed list, `start_new` | none | **sash-wm** and **shell**: role, list, start |

### What can be known truthfully

**Password being typed.** Ask the terminal device: lines on, echo off. Tested: right for a shell's
hidden read and Python's password prompt, and not set at a bash prompt or for a plain program
[measured]. sudo and ssh's own local questions work the same way [guess].
*Wrong when:* the question comes from another computer over ssh (not seen), from a program that
draws its own field (not seen), or a program turns echo off for another reason (shown wrongly).
Say "Hidden as you type", which is always true, rather than promising it is a password.

**Administrator.** Look at the program in front on that terminal and whether it runs as root, from
`/proc`. Never from the title or prompt. *Wrong when:* root is on another computer or in a
container (not seen), or a program briefly gains root itself, such as `passwd` (shown).
It is a reminder, not a safeguard. sudo was not tested, since no password was allowed.

**Another computer.** The program in front is ssh; the name is the one typed. *Wrong when:* ssh runs
inside tmux or a script, or the name is an alias. OSC 7 can also carry a name, but any printed file
can fake it, so it must not decide this.

**A command finished.** Needs the shell script. The design's "all 41 passed" cannot be known: it
would mean guessing from the text. Recommend the command's name, the time and the exit code.

### A tab dragged out

The shell's connection and the text both live in the process, so moving them to another process means
handing over an open descriptor, 25 to 160 MB of history and every mode. Two ways:

- **One process with several windows for tabs dragged out (recommended).** Nothing moves. The cost: if
  that process fails, its windows go together. New windows by key still get their own process.
- Hand it to a new process. Keeps the rule "each window is its own process", but is fragile and the
  hardest code in the app.

Dropping a tab on another process's window would not work with the first way. That is a known limit.

### The drop-down terminal

It must appear above other windows, slide, hide while its shell runs, and stay out of the dock and
switchers. Giving a terminal the panel protocol would hand a powerful right to the app that shows the
least trusted text. Recommend that sash-wm places one marked Terminal window itself. No new right.

## 4. The shell script

It only adds marks around the prompt and commands. It draws nothing and leaves the prompt as it is.
Files are root's, in `/usr/share/sash/terminal/`. No file of the user's is changed.

| Shell (trixie) | How it is loaded | State |
|---|---|---|
| bash 5.2.37 | `--rcfile` with our file, which first reads `/etc/bash.bashrc` and `~/.bashrc` | **Works** in a sealed test with a made-up home: own prompt, own alias and own PROMPT_COMMAND kept; exit codes 0, 1 and 127 reported [measured, on the host's bash] |
| zsh 5.9 | `ZDOTDIR` points at our folder; our file puts the user's back and reads theirs | [read: kitty's documentation]. Not tested: zsh is not installed here |
| fish 4.0.2 | nothing needed: fish marks prompts and tells the folder itself since 4.0.0 | **Works** with no script on 4.9.3 [measured]; 4.0 from its change log [read] |

Notes: `--rcfile` is for a shell that is not a login shell, as most Linux terminals start it. If the
user's settings end with `exec` another shell, or replace the prompt after ours, the marks are lost and
the terminal still works. fish asks the terminal questions when it starts; we must answer them, or its
start may stall [guess].

**Without the script** (another shell, ssh, root's shell): tabs, splits, search, links, folder of a new
tab (from `/proc`), program name, password, administrator and "still running" all work. **Missing:** the
command strip, copying a whole output, previous and next command, finished notices.

## 5. Security and privacy

**Everything printed is untrusted.** A file shown with `cat` can hold any code.

- **Never write printed text back.** Answers to programs come from a fixed list (what kind of terminal,
  cursor position, colours, size). No title or clipboard reports.
- **Caps on everything:** title 1 024 bytes as client text, any OSC 64 KB, a link 2 KB, accents per
  letter 9, clipboard 4 MiB, title and keyboard-mode stacks 16. (PROPOSAL)
- **Links** open only on Ctrl+click, with the real address in the tooltip. Only http, https, mailto and
  local files. Never run a file: open it with its default app, and never a `.desktop` file.
- **Clipboard:** a program may copy, as the design says, but only in the focused window, and a short
  message should say so. Reading asks each time.
- **Paste:** strip ESC and other control codes, so pasted text cannot end the paste early and run.
- **Marks can be faked** by any output, so they only drive comfort. A faked mark must never decide the
  paste question, the closing question or the Administrator state.
- **Notices** hold the command's name, which can be private: keep "Show" but no output text.

**Starting the shell.** Our own code, no shell in between:

- The user's shell from the password database, checked against `/etc/shells`; else `/bin/bash`, `/bin/sh`.
- A new session with the terminal as its controlling terminal; signals reset.
- The environment built from an allowed list, as sash-wm does, plus `TERM=xterm-256color`,
  `COLORTERM=truecolor`, DISPLAY and WAYLAND_DISPLAY. **Never WAYLAND_SOCKET** or a startup token.
- Every descriptor but 0, 1 and 2 closed. This matters more here than in any other app: privilege
  belongs to whoever holds the connection. A test must list the shell's descriptors.
- Closing sends a hangup, then waits without blocking. The end is seen through a pidfd.

**The Terminal's role in sash-wm:** Files' small role (read settings, blur, bar) and the two "open"
requests. No layer-shell, window list, capture or changing settings. Programs in it connect as
ordinary clients.

**Nothing from the screen is kept or logged:** no logger, history in memory only, panics by place only,
no text in the debug recorder. Core dumps should be turned off for the process, but back on for its shell.
Text types get no Debug output.

**Memory limit:** programs started here share the app's scope. If a build runs out of memory, the
Terminal could be ended with it. Each shell should get a scope of its own.

## 6. Where the design and today's rules disagree

| # | Matter | Today | Recommendation |
|---|---|---|---|
| 1 | Super+Enter | **In every build**, not debug only as assumed: it starts foot, the recovery terminal | Start Terminal. Fall back to foot if it is missing or ends within 2 s |
| 2 | Recovery terminal | must work when Sash's own toolkit is broken | Keep foot as a fallback for good |
| 3 | Super + key above Tab | free | Accept. Match the key's place, since it is ½ on a Danish keyboard |
| 4 | Ctrl+Shift keys | only Ctrl+Shift+Escape is Sash's | No clash |
| 5 | Alt+1..9, Alt+arrows | free with Super as mod; clash only when nested | Accept. Shell programs lose them; pass them on when there is one tab or one part |
| 6 | Shift+PageUp, Ctrl +/-/0 | free | Accept; Shift+PageUp goes to the program on the other screen |
| 7 | Terminal's settings | the settings list is closed | Keep them in the app's own 0600 file, as Files keeps its view |
| 8 | "Changes count at once in every window" | each window its own process | Watch that file |
| 9 | A tile has no bar | same rule | Agrees. But **Administrator, Password and the host then vanish**: bring the slim row back for those, as the design does for tabs |
| 10 | Red bar | the app's first 34 rows are the bar, so it can paint red with no protocol change | sash-wm draws the buttons' glyphs. In light their colour is 1.66:1 on the red [measured]. Needs a "dark bar" request |
| 11 | Name `sash-term` | sash-<role>, plain names; crates need approval | Crate and program `sash-terminal`, shown as "Terminal" |
| 12 | Type | DM Sans everywhere is on a branch; JetBrains Mono is bundled | Fits once that branch is in. JetBrains Mono has no true italic: slanted, as now |
| 13 | Colours | none in code that is not in docs/design.md | Put the palette there first. It passes 4.5:1 on glass over white and black pictures, except **dark theme's Black: 1.02:1** at worst [measured]. Normal for terminals; accept and note it |
| 14 | Quoted path `'~/Documents/...'` | a shell does not expand ~ inside quotes | Insert the full path. The design's example would not work |
| 15 | Smallest window 280x120 | smallest tile 233x144 | Accept; a narrow tile cuts the text |
| 16 | "Close this tab?" and paste questions | confirm only what is destructive | Both fit |
| 17 | Glass 10% setting | three glass strengths for everything | "As Sash" until changed there, as the design says |

Found on the way, outside this task: sash-text looks for the Chinese, Japanese and Korean font only at
Debian's path. On this Arch computer it is elsewhere, so those characters are drawn as boxes in every
Sash app.

## 7. Steps

A report and a stop after each. **Tests in every step:** a made-up home, a cleared environment, a fake or
sealed shell (`--norc`, or a stand-in program), no buses, no real display; the approach of sash-wm's
`sealed.rs`. Fixed clock, goldens in dark and light at 1, 1.5 and 2.

1. **T1, a terminal.** One window, one shell; the letter store; keyboard and mouse for programs;
   colours, history, rewrap, selecting, copy and paste with its question, text size; closing question,
   "The shell has ended"; password and administrator; role, icon, dock and launcher; Super+Enter with foot
   behind it. *Also tests:* the splitter and parser with random bytes (long runs), the caps, no descriptor
   or variable leaks, nothing in logs, speed against section 2, and vim, less, htop and tmux by hand.
   *Left out:* tabs, splits, marks, links, settings.
2. **T2, tabs and finding.** Tabs, new tab in the same folder, search, links and paths, menu, dropping
   files, "another computer". Protocols for Files and for a line in Text Editor. *Left out:* dragging a
   tab out.
3. **T3, the shell script.** bash, zsh and fish; command strip, copy output, previous and next command,
   finished notices, attention. *Tests:* each shell sealed, with awkward made-up prompts.
4. **T4, splits and settings.** Splits, the settings window, light theme details, asking before the
   clipboard is read (until then reading is refused).
5. **T5, windows.** Tabs dragged out and in, and the drop-down terminal in sash-wm. *Tests:* animations
   off, several monitors, lock while it is open.
6. **T6, screen reader.** With accessibility step A4.

## 8. Decisions only the owner can make

1. **Use `alacritty_terminal` and its seven helper crates?** Yes: it saves the hardest code, and we can
   replace it later.
2. **Create the crate `sash-terminal`, shown as "Terminal"?** Yes: it follows the naming rule; the design's
   "sash-term" does not.
3. **Super+Enter opens it, with foot kept behind it?** Yes: you still get a terminal if Sash's own fails.
4. **Add the new key, Super and the key above Tab?** Yes: nothing uses it.
5. **Keep the Terminal's settings in its own file, outside Sash's closed list?** Yes: they concern one app
   and sash-wm has no use for them.
6. **May tabs dragged out share one process?** Yes: nothing has to be moved, so a running program is safe.
7. **Show the slim row in a tile when you are administrator, on another computer or typing a password?**
   Yes: otherwise the warning is missing exactly where most windows are.
8. **Finished notices without "all 41 passed"?** Yes: Sash cannot know it, only the time and exit code.
9. **Accept about 120 pictures a second for a full 5120x1440 window that changes everywhere?** Yes: the
   alternative is GPU drawing, with a slower start for every window.

## Sources

- crates.io pages and published source of alacritty_terminal 0.26.0, vte 0.15.0, vt100 0.18.1,
  libghostty-vt 0.2.2, ghostty-vt 0.9.0+ghostty-vt.1.0.1, tattoy-wezterm-term 0.1.0-fork.5.
- Fixes after 0.26.0: github.com/alacritty/alacritty commits 32edde84f5 (scroll crash, issue 9135),
  407c3980a8 (search loop, issue 9134), ede2ac144d (accents), 542147067d (keyboard stack).
- vte's change log: github.com/alacritty/vte, CHANGELOG.md.
- Loading the script: kitty's docs/shell-integration.rst; ghostty.org/docs/features/shell-integration.
- fish: CHANGELOG.rst, 4.0.0 (OSC 133 and OSC 7). Versions in trixie: sources.debian.org. Zig:
  packages.debian.org has no such package in the three suites.
- Sash: docs/plan.md (M17 E1), docs/gpu-drawing-investigation.md, docs/trust.md, docs/keybinds.md,
  the protocols folder and the crates named above.
- Only documentation of other terminals was read, plus the engines' own source; no code was copied.

The probe is in `/mnt/build/sash/term-probe` (257 MB, may be deleted). It is not Sash code.

## Raw output

New crates (`cargo tree`, normal and build, x86_64 Linux) compared with Cargo.lock at 5f23930, for
alacritty_terminal: NEW alacritty_terminal 0.26.0, home 0.5.12, lock_api 0.4.14, parking_lot 0.12.5,
parking_lot_core 0.9.12, rustix-openpty 0.2.0, signal-hook 0.4.6, vte 0.15.0; base64 0.22.1 beside
0.23.1; the rest are there already, some with an older patch version.

```
[13:04:56 load 11.07 6.28 4.09, other rustc/cargo running: 0]

== DRAWING on the CPU into a buffer in memory (one thread unless said). Text area only, 13 px padding.
fallback fonts found: ["Manrope", "DM Sans", "JetBrains Mono"]
-- grid 100x30, scale 1: buffer 826x536 = 1.8 MB
typical (1073 cells with ink): whole grid, cell masks                      p50      210 p95      238 p99      309 max      408 us  (n=400)
typical: whole grid, cell masks, 2 threads (started each frame)            p50      129 p95      186 p99      207 max      211 us  (n=400)
typical: whole grid, cell masks, 4 threads (started each frame)            p50       83 p95      100 p99      139 max      333 us  (n=400)
typical: whole grid, sash-text lines as today                              p50     1631 p95     1783 p99     1812 max     1812 us  (n=40)
typical: one line changed (typing)                                         p50        7 p95       13 p99       14 max       15 us  (n=400)
typical: three lines changed                                               p50       20 p95       34 p99       36 max       37 us  (n=400)
typical: scrolled 1 lines: copy the rest from the last buffer, draw 1      p50       25 p95       27 p99       32 max       37 us  (n=400)
typical: scrolled 3 lines: copy the rest from the last buffer, draw 3      p50       30 p95       33 p99       38 max       43 us  (n=400)
dense (2482 cells with ink): whole grid, cell masks                        p50      516 p95      533 p99      545 max      703 us  (n=400)
dense: whole grid, cell masks, 2 threads (started each frame)              p50      279 p95      402 p99      416 max      436 us  (n=400)
dense: whole grid, cell masks, 4 threads (started each frame)              p50      162 p95      180 p99      218 max      367 us  (n=400)
dense: whole grid, sash-text lines as today                                p50     3084 p95     3211 p99     3280 max     3280 us  (n=40)
dense: one line changed (typing)                                           p50       17 p95       18 p99       21 max       22 us  (n=400)
dense: three lines changed                                                 p50       52 p95       56 p99       59 max       63 us  (n=400)
dense: scrolled 1 lines: copy the rest from the last buffer, draw 1        p50       41 p95       47 p99       54 max       61 us  (n=400)
dense: scrolled 3 lines: copy the rest from the last buffer, draw 3        p50       73 p95       77 p99       81 max      105 us  (n=400)
unicode (1636 cells with ink): whole grid, cell masks                      p50      591 p95      599 p99      611 max      778 us  (n=400)
unicode: whole grid, cell masks, 2 threads (started each frame)            p50      319 p95      466 p99      476 max      494 us  (n=400)
unicode: whole grid, cell masks, 4 threads (started each frame)            p50      187 p95      241 p99      271 max      322 us  (n=400)
unicode: whole grid, sash-text lines as today                              p50     4350 p95     4565 p99     5242 max     5242 us  (n=40)
unicode: one line changed (typing)                                         p50       20 p95       20 p99       23 max       24 us  (n=400)
unicode: three lines changed                                               p50       59 p95       63 p99       65 max       70 us  (n=400)
unicode: scrolled 1 lines: copy the rest from the last buffer, draw 1      p50       40 p95       45 p99       52 max       63 us  (n=400)
unicode: scrolled 3 lines: copy the rest from the last buffer, draw 3      p50       78 p95       91 p99      104 max      171 us  (n=400)
-- grid 316x81 (2560x1440), scale 1: buffer 2554x1403 = 14.3 MB
typical (2878 cells with ink): whole grid, cell masks                      p50      736 p95      750 p99      796 max      882 us  (n=400)
typical: whole grid, cell masks, 2 threads (started each frame)            p50      480 p95      641 p99      668 max      724 us  (n=400)
typical: whole grid, cell masks, 4 threads (started each frame)            p50      257 p95      316 p99      375 max      411 us  (n=400)
typical: whole grid, sash-text lines as today                              p50     5599 p95     5651 p99     5676 max     5676 us  (n=40)
typical: one line changed (typing)                                         p50        8 p95       18 p99       19 max       19 us  (n=400)
typical: three lines changed                                               p50       27 p95       47 p99       53 max       56 us  (n=400)
typical: scrolled 1 lines: copy the rest from the last buffer, draw 1      p50      249 p95      333 p99      381 max      416 us  (n=400)
typical: scrolled 3 lines: copy the rest from the last buffer, draw 3      p50      259 p95      323 p99      379 max      423 us  (n=400)
dense (21881 cells with ink): whole grid, cell masks                       p50     4562 p95     5306 p99     5596 max     7207 us  (n=400)
dense: whole grid, cell masks, 2 threads (started each frame)              p50     3005 p95     3419 p99     3622 max     3827 us  (n=400)
dense: whole grid, cell masks, 4 threads (started each frame)              p50     1327 p95     1590 p99     1636 max     1901 us  (n=400)
dense: whole grid, sash-text lines as today                                p50    27336 p95    27621 p99    27666 max    27666 us  (n=40)
dense: one line changed (typing)                                           p50       62 p95       80 p99       86 max       92 us  (n=400)
dense: three lines changed                                                 p50      177 p95      190 p99      211 max      288 us  (n=400)
dense: scrolled 1 lines: copy the rest from the last buffer, draw 1        p50      870 p95     1108 p99     1223 max     1319 us  (n=400)
dense: scrolled 3 lines: copy the rest from the last buffer, draw 3        p50     1087 p95     1275 p99     1382 max     1526 us  (n=400)
unicode (13969 cells with ink): whole grid, cell masks                     p50     5801 p95     6085 p99     6495 max     6719 us  (n=400)
unicode: whole grid, cell masks, 2 threads (started each frame)            p50     3343 p95     3763 p99     3965 max     4027 us  (n=400)
unicode: whole grid, cell masks, 4 threads (started each frame)            p50     1494 p95     1819 p99     1919 max     2070 us  (n=400)
unicode: whole grid, sash-text lines as today                              p50    37134 p95    38837 p99    39745 max    39745 us  (n=40)
unicode: one line changed (typing)                                         p50       68 p95       86 p99       93 max      117 us  (n=400)
unicode: three lines changed                                               p50      190 p95      209 p99      228 max      261 us  (n=400)
unicode: scrolled 1 lines: copy the rest from the last buffer, draw 1      p50      871 p95     1063 p99     1220 max     1262 us  (n=400)
unicode: scrolled 3 lines: copy the rest from the last buffer, draw 3      p50     1080 p95     1234 p99     1295 max     1362 us  (n=400)
-- grid 636x81 (5120x1440), scale 1: buffer 5114x1403 = 28.7 MB
typical (2878 cells with ink): whole grid, cell masks                      p50     2085 p95     2348 p99     2491 max     2668 us  (n=400)
typical: whole grid, cell masks, 2 threads (started each frame)            p50     1189 p95     1374 p99     1457 max     1490 us  (n=400)
typical: whole grid, cell masks, 4 threads (started each frame)            p50      593 p95      764 p99      925 max      987 us  (n=400)
typical: whole grid, sash-text lines as today                              p50     7125 p95     7433 p99     7450 max     7450 us  (n=40)
typical: one line changed (typing)                                         p50       25 p95       51 p99       61 max       69 us  (n=400)
typical: three lines changed                                               p50       51 p95       81 p99       95 max      102 us  (n=400)
typical: scrolled 1 lines: copy the rest from the last buffer, draw 1      p50     4321 p95     4762 p99     4975 max     5061 us  (n=400)
typical: scrolled 3 lines: copy the rest from the last buffer, draw 3      p50     2593 p95     3037 p99     3119 max     3209 us  (n=400)
dense (44232 cells with ink): whole grid, cell masks                       p50    10420 p95    10584 p99    10839 max    16677 us  (n=400)
dense: whole grid, cell masks, 2 threads (started each frame)              p50     5597 p95     6254 p99     6585 max     7986 us  (n=400)
dense: whole grid, cell masks, 4 threads (started each frame)              p50     2903 p95     3232 p99     3393 max     3495 us  (n=400)
dense: whole grid, sash-text lines as today                                p50    55493 p95    62434 p99    65134 max    65134 us  (n=40)
dense: one line changed (typing)                                           p50      129 p95      149 p99      154 max      162 us  (n=400)
dense: three lines changed                                                 p50      360 p95      385 p99      409 max      446 us  (n=400)
dense: scrolled 1 lines: copy the rest from the last buffer, draw 1        p50     4440 p95     4863 p99     5035 max     5088 us  (n=400)
dense: scrolled 3 lines: copy the rest from the last buffer, draw 3        p50     2851 p95     3312 p99     3418 max     3487 us  (n=400)
unicode (28000 cells with ink): whole grid, cell masks                     p50    11399 p95    11584 p99    11705 max    11755 us  (n=400)
unicode: whole grid, cell masks, 2 threads (started each frame)            p50     6203 p95     6883 p99     7216 max     7339 us  (n=400)
unicode: whole grid, cell masks, 4 threads (started each frame)            p50     3214 p95     4705 p99     5330 max     6189 us  (n=400)
unicode: whole grid, sash-text lines as today                              p50    75286 p95    77400 p99    77661 max    77661 us  (n=40)
unicode: one line changed (typing)                                         p50      140 p95      167 p99      182 max      193 us  (n=400)
unicode: three lines changed                                               p50      411 p95      459 p99      576 max      655 us  (n=400)
unicode: scrolled 1 lines: copy the rest from the last buffer, draw 1      p50     4408 p95     4823 p99     5026 max     5087 us  (n=400)
unicode: scrolled 3 lines: copy the rest from the last buffer, draw 3      p50     2886 p95     3281 p99     3401 max     3437 us  (n=400)
glyph masks kept: 400 (67 KB)
-- grid 100x30, scale 1.5: buffer 1240x805 = 4.0 MB
typical (1073 cells with ink): whole grid, cell masks                      p50      383 p95      397 p99      413 max      467 us  (n=400)
typical: one line changed (typing)                                         p50       12 p95       23 p99       25 max       29 us  (n=400)
typical: three lines changed                                               p50       39 p95       58 p99       67 max       70 us  (n=400)
typical: scrolled 1 lines: copy the rest from the last buffer, draw 1      p50       55 p95       63 p99       90 max      254 us  (n=400)
typical: scrolled 3 lines: copy the rest from the last buffer, draw 3      p50       63 p95       69 p99       74 max       80 us  (n=400)
dense (2482 cells with ink): whole grid, cell masks                        p50      956 p95     1012 p99     1064 max     1223 us  (n=400)
dense: one line changed (typing)                                           p50       32 p95       35 p99       38 max       51 us  (n=400)
dense: three lines changed                                                 p50       95 p95      106 p99      122 max      135 us  (n=400)
dense: scrolled 1 lines: copy the rest from the last buffer, draw 1        p50       86 p95       92 p99      103 max      160 us  (n=400)
dense: scrolled 3 lines: copy the rest from the last buffer, draw 3        p50      147 p95      161 p99      169 max      220 us  (n=400)
unicode (1636 cells with ink): whole grid, cell masks                      p50     1147 p95     1224 p99     1256 max     1283 us  (n=400)
unicode: one line changed (typing)                                         p50       37 p95       43 p99       46 max       49 us  (n=400)
unicode: three lines changed                                               p50      113 p95      130 p99      138 max      173 us  (n=400)
unicode: scrolled 1 lines: copy the rest from the last buffer, draw 1      p50       86 p95       92 p99      147 max      170 us  (n=400)
unicode: scrolled 3 lines: copy the rest from the last buffer, draw 3      p50      158 p95      172 p99      186 max      314 us  (n=400)
-- grid 316x81 (2560x1440), scale 1.5: buffer 3832x2106 = 32.3 MB
typical (2878 cells with ink): whole grid, cell masks                      p50     2763 p95     3284 p99     3882 max     4164 us  (n=400)
typical: one line changed (typing)                                         p50       34 p95       60 p99       73 max       77 us  (n=400)
typical: three lines changed                                               p50       80 p95      138 p99      162 max      223 us  (n=400)
typical: scrolled 1 lines: copy the rest from the last buffer, draw 1      p50     3550 p95     4245 p99     4412 max     4541 us  (n=400)
typical: scrolled 3 lines: copy the rest from the last buffer, draw 3      p50     3053 p95     3719 p99     4067 max    10004 us  (n=400)
dense (21881 cells with ink): whole grid, cell masks                       p50     9299 p95     9514 p99    10242 max    10829 us  (n=400)
dense: one line changed (typing)                                           p50      111 p95      140 p99      152 max      155 us  (n=400)
dense: three lines changed                                                 p50      319 p95      362 p99      381 max      395 us  (n=400)
dense: scrolled 1 lines: copy the rest from the last buffer, draw 1        p50     3302 p95     4089 p99     4230 max     4320 us  (n=400)
dense: scrolled 3 lines: copy the rest from the last buffer, draw 3        p50     3223 p95     3873 p99     3932 max     3987 us  (n=400)
unicode (13969 cells with ink): whole grid, cell masks                     p50    10883 p95    11040 p99    11198 max    11770 us  (n=400)
unicode: one line changed (typing)                                         p50      130 p95      157 p99      162 max      252 us  (n=400)
unicode: three lines changed                                               p50      369 p95      398 p99      426 max      428 us  (n=400)
unicode: scrolled 1 lines: copy the rest from the last buffer, draw 1      p50     3298 p95     4008 p99     4106 max     4159 us  (n=400)
unicode: scrolled 3 lines: copy the rest from the last buffer, draw 3      p50     3258 p95     3887 p99     3969 max     3986 us  (n=400)
glyph masks kept: 400 (145 KB)
-- grid 100x30, scale 2: buffer 1652x1072 = 7.1 MB
typical (1073 cells with ink): whole grid, cell masks                      p50      616 p95      650 p99      807 max     1147 us  (n=400)
typical: one line changed (typing)                                         p50       20 p95       38 p99       40 max       45 us  (n=400)
typical: three lines changed                                               p50       65 p95       95 p99      113 max      136 us  (n=400)
typical: scrolled 1 lines: copy the rest from the last buffer, draw 1      p50      112 p95      140 p99      157 max      195 us  (n=400)
typical: scrolled 3 lines: copy the rest from the last buffer, draw 3      p50      125 p95      159 p99      172 max      287 us  (n=400)
dense (2482 cells with ink): whole grid, cell masks                        p50     1455 p95     1563 p99     1701 max     2054 us  (n=400)
dense: one line changed (typing)                                           p50       48 p95       53 p99       60 max       65 us  (n=400)
dense: three lines changed                                                 p50      146 p95      172 p99      177 max      178 us  (n=400)
dense: scrolled 1 lines: copy the rest from the last buffer, draw 1        p50      159 p95      202 p99      254 max      348 us  (n=400)
dense: scrolled 3 lines: copy the rest from the last buffer, draw 3        p50      241 p95      296 p99      331 max      430 us  (n=400)
unicode (1636 cells with ink): whole grid, cell masks                      p50     1712 p95     1949 p99     2199 max     2520 us  (n=400)
unicode: one line changed (typing)                                         p50       58 p95       80 p99       87 max       93 us  (n=400)
unicode: three lines changed                                               p50      175 p95      213 p99      262 max      330 us  (n=400)
unicode: scrolled 1 lines: copy the rest from the last buffer, draw 1      p50      160 p95      217 p99      247 max      633 us  (n=400)
unicode: scrolled 3 lines: copy the rest from the last buffer, draw 3      p50      273 p95      345 p99      379 max      432 us  (n=400)
-- grid 316x81 (2560x1440), scale 2: buffer 5108x2806 = 57.3 MB
typical (2878 cells with ink): whole grid, cell masks                      p50     4833 p95     5351 p99     5645 max     5796 us  (n=400)
typical: one line changed (typing)                                         p50       57 p95       98 p99      113 max      118 us  (n=400)
typical: three lines changed                                               p50      119 p95      180 p99      226 max      285 us  (n=400)
typical: scrolled 1 lines: copy the rest from the last buffer, draw 1      p50     5443 p95     6090 p99     6437 max     6617 us  (n=400)
typical: scrolled 3 lines: copy the rest from the last buffer, draw 3      p50     6076 p95     6404 p99     6574 max     6662 us  (n=400)
dense (21881 cells with ink): whole grid, cell masks                       p50    15563 p95    15828 p99    15883 max    15970 us  (n=400)
dense: one line changed (typing)                                           p50      196 p95      215 p99      224 max      236 us  (n=400)
dense: three lines changed                                                 p50      500 p95      541 p99      598 max      749 us  (n=400)
dense: scrolled 1 lines: copy the rest from the last buffer, draw 1        p50     5537 p95     5991 p99     6214 max     6326 us  (n=400)
dense: scrolled 3 lines: copy the rest from the last buffer, draw 3        p50     6389 p95     6764 p99     6946 max     7123 us  (n=400)
unicode (13969 cells with ink): whole grid, cell masks                     p50    16742 p95    17071 p99    17374 max    17846 us  (n=400)
unicode: one line changed (typing)                                         p50      205 p95      222 p99      238 max      282 us  (n=400)
unicode: three lines changed                                               p50      559 p95      595 p99      618 max      721 us  (n=400)
unicode: scrolled 1 lines: copy the rest from the last buffer, draw 1      p50     5446 p95     5942 p99     6174 max     6278 us  (n=400)
unicode: scrolled 3 lines: copy the rest from the last buffer, draw 3      p50     6440 p95     6764 p99     6926 max     7008 us  (n=400)
glyph masks kept: 400 (259 KB)
start: TextStack + all 376 ASCII masks (regular, bold, slanted): 2.4 ms
[13:06:35 load 4.11 5.21 3.92, other rustc/cargo running: 0]

== PARSING: 32 MiB in 64 KiB pieces, 10 000 lines kept, history already full; MiB/s, and us per piece
100x30               plain                alacritty_terminal                76 MiB/s   piece p50    862 p95   1010 p99   1104 us
100x30               plain                alacritty_terminal+splitter       76 MiB/s   piece p50    888 p95   1017 p99   1093 us
100x30               plain                vte alone (no grid)             2153 MiB/s   piece p50     28 p95     34 p99     37 us
100x30               plain                vt100 (no rewrap)                 39 MiB/s   piece p50   1615 p95   1984 p99   2046 us
100x30               coloured             alacritty_terminal               120 MiB/s   piece p50    566 p95    617 p99    632 us
100x30               coloured             alacritty_terminal+splitter      115 MiB/s   piece p50    581 p95    640 p99    710 us
100x30               coloured             vte alone (no grid)              393 MiB/s   piece p50    158 p95    164 p99    168 us
100x30               coloured             vt100 (no rewrap)                 94 MiB/s   piece p50    698 p95    777 p99    813 us
100x30               unicode              alacritty_terminal                77 MiB/s   piece p50    836 p95    992 p99   1063 us
100x30               unicode              alacritty_terminal+splitter       78 MiB/s   piece p50    836 p95    983 p99   1021 us
100x30               unicode              vte alone (no grid)              491 MiB/s   piece p50    127 p95    132 p99    137 us
100x30               unicode              vt100 (no rewrap)                 59 MiB/s   piece p50   1118 p95   1271 p99   1305 us
100x30               full-screen program  alacritty_terminal               201 MiB/s   piece p50    311 p95    344 p99    358 us
100x30               full-screen program  alacritty_terminal+splitter      197 MiB/s   piece p50    315 p95    343 p99    408 us
100x30               full-screen program  vte alone (no grid)              448 MiB/s   piece p50    139 p95    144 p99    150 us
100x30               full-screen program  vt100 (no rewrap)                150 MiB/s   piece p50    413 p95    426 p99    518 us
316x81 (2560x1440)   plain                alacritty_terminal                75 MiB/s   piece p50    880 p95   1041 p99   1137 us
316x81 (2560x1440)   plain                alacritty_terminal+splitter       76 MiB/s   piece p50    873 p95   1023 p99   1104 us
316x81 (2560x1440)   coloured             alacritty_terminal               121 MiB/s   piece p50    554 p95    602 p99    636 us
316x81 (2560x1440)   coloured             alacritty_terminal+splitter      116 MiB/s   piece p50    559 p95    626 p99    691 us
316x81 (2560x1440)   unicode              alacritty_terminal                76 MiB/s   piece p50    861 p95   1012 p99   1051 us
316x81 (2560x1440)   unicode              alacritty_terminal+splitter       76 MiB/s   piece p50    855 p95   1018 p99   1068 us
316x81 (2560x1440)   full-screen program  alacritty_terminal               216 MiB/s   piece p50    278 p95    325 p99    547 us
316x81 (2560x1440)   full-screen program  alacritty_terminal+splitter      202 MiB/s   piece p50    302 p95    320 p99    578 us
636x81 (5120x1440)   plain                alacritty_terminal                76 MiB/s   piece p50    888 p95   1015 p99   1116 us
636x81 (5120x1440)   plain                alacritty_terminal+splitter       75 MiB/s   piece p50    904 p95   1025 p99   1113 us
636x81 (5120x1440)   plain                vte alone (no grid)             2136 MiB/s   piece p50     28 p95     34 p99     40 us
636x81 (5120x1440)   plain                vt100 (no rewrap)                 13 MiB/s   piece p50   4819 p95   5230 p99   5668 us
636x81 (5120x1440)   coloured             alacritty_terminal               121 MiB/s   piece p50    553 p95    608 p99    667 us
636x81 (5120x1440)   coloured             alacritty_terminal+splitter      117 MiB/s   piece p50    573 p95    622 p99    639 us
636x81 (5120x1440)   coloured             vte alone (no grid)              394 MiB/s   piece p50    158 p95    163 p99    168 us
636x81 (5120x1440)   coloured             vt100 (no rewrap)                 36 MiB/s   piece p50   1819 p95   1995 p99   2040 us
636x81 (5120x1440)   unicode              alacritty_terminal                75 MiB/s   piece p50    877 p95   1038 p99   1093 us
636x81 (5120x1440)   unicode              alacritty_terminal+splitter       76 MiB/s   piece p50    867 p95   1003 p99   1125 us
636x81 (5120x1440)   unicode              vte alone (no grid)              487 MiB/s   piece p50    127 p95    134 p99    142 us
636x81 (5120x1440)   unicode              vt100 (no rewrap)                 18 MiB/s   piece p50   3386 p95   3779 p99   3946 us
636x81 (5120x1440)   full-screen program  alacritty_terminal               207 MiB/s   piece p50    527 p95    591 p99    608 us
636x81 (5120x1440)   full-screen program  alacritty_terminal+splitter      194 MiB/s   piece p50    565 p95    611 p99    622 us
636x81 (5120x1440)   full-screen program  vte alone (no grid)              463 MiB/s   piece p50    135 p95    139 p99    143 us
636x81 (5120x1440)   full-screen program  vt100 (no rewrap)                143 MiB/s   piece p50    435 p95    443 p99    452 us
[13:06:55 load 3.58 5.02 3.88, other rustc/cargo running: 0]

== A PTY END TO END: /usr/bin/cat of 256 MiB through a PTY into the grid
100x30               buffer   4096:     69 MiB/s, 4092 bytes a read
100x30               buffer  65536:     70 MiB/s, 6495 bytes a read
316x81 (2560x1440)   buffer   4096:     68 MiB/s, 4094 bytes a read
316x81 (2560x1440)   buffer  65536:     69 MiB/s, 6368 bytes a read
636x81 (5120x1440)   buffer   4096:     69 MiB/s, 4091 bytes a read
636x81 (5120x1440)   buffer  65536:     68 MiB/s, 6297 bytes a read
[13:07:17 load 3.23 4.82 3.85, other rustc/cargo running: 0]

== REWRAP while a window edge is dragged, 10 000 lines, one column per step
100x30                                                                     p50      687 p95     1000 p99     1269 max     1281 us  (n=200)
316x81 (2560x1440)                                                         p50      205 p95      455 p99      595 max      987 us  (n=200)
636x81 (5120x1440)                                                         p50      208 p95      477 p99      678 max      713 us  (n=200)
[13:07:18 load 3.23 4.82 3.85, other rustc/cargo running: 0]


100x30 plain: +24.8 MB resident, 10000 lines in history, cells alone would be 24.1 MB
  rewrap of it all: narrower 3.5 ms, back 1.4 ms

100x30 coloured: +24.8 MB resident, 10000 lines in history, cells alone would be 24.1 MB
  rewrap of it all: narrower 3.5 ms, back 1.4 ms

100x30 unicode: +27.8 MB resident, 10000 lines in history, cells alone would be 24.1 MB
  rewrap of it all: narrower 2.1 ms, back 0.6 ms

316x81 plain: +77.7 MB resident, 10000 lines in history, cells alone would be 76.5 MB
  rewrap of it all: narrower 2.2 ms, back 0.8 ms

316x81 coloured: +77.6 MB resident, 10000 lines in history, cells alone would be 76.5 MB
  rewrap of it all: narrower 2.5 ms, back 0.7 ms

316x81 unicode: +80.6 MB resident, 10000 lines in history, cells alone would be 76.5 MB
  rewrap of it all: narrower 2.8 ms, back 0.5 ms

636x81 plain: +155.7 MB resident, 10000 lines in history, cells alone would be 153.9 MB
  rewrap of it all: narrower 3.1 ms, back 0.6 ms

636x81 coloured: +155.8 MB resident, 10000 lines in history, cells alone would be 153.9 MB
  rewrap of it all: narrower 2.3 ms, back 1.3 ms

636x81 unicode: +158.8 MB resident, 10000 lines in history, cells alone would be 153.9 MB
  rewrap of it all: narrower 2.6 ms, back 0.6 ms
[13:07:18 load 3.23 4.82 3.85, other rustc/cargo running: 0]

== MARKS: OSC 133 found by the splitter, kept in a cell (free flag bit 0x8000 + underline colour as a number)
100 columns                        marks written 500, found 500, at the right text 500, in order true
rewrapped to 60 columns            marks written 500, found 500, at the right text 500, in order true
rewrapped to 23 columns            marks written 500, found 500, at the right text 500, in order true
rewrapped to 7 columns             marks written 500, found 208, at the right text 208, in order true
rewrapped to 200 columns           marks written 500, found 208, at the right text 208, in order true
rewrapped to 100 columns           marks written 500, found 208, at the right text 208, in order true
scrolled to the top                marks written 500, found 208, at the right text 208, in order true

== KNOWN FAULTS of 0.26.0
scroll region while scrolled back: Ok((100, 7, 1920))
64 MB of combining accents on one cell: +135 MB
64 MB of unfinished title: +68 MB
the same through the splitter: +1.1 MB
model name	: AMD Ryzen 7 7700X 8-Core Processor
powersave
7.3.9-1-cachyos-eac

(run again with the correction: position before, after, history, cells)
scroll region while scrolled back: Ok((100, 7, 7, 1920))

shell script, bash (host), made-up home, no network:
ESC]133;A mine ~> ESC]133;B hello / ESC]133;C hi from my alias / ESC]133;D;0 ... false D;1 ... sudo-not-there D;127
fish 4.9.3, no script: OSC 7, 133;A, 133;B, 133;C;cmdline_url=..., 133;D;127 sent by fish itself

terminal flags seen from the outside (canonical, echo, program in front):
bash prompt: no, no, bash | sleep: yes, yes, sleep | read -s: yes, no, bash
Python getpass: yes, no, python3 | cat: yes, yes, cat
```
