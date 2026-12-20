<!-- SPDX-License-Identifier: Apache-2.0 -->
# Keeping the clipboard after its app closes: investigation (2026-12-20)

The owner asked (2026-12-20) that what was copied survive the copying app closing, as it
does on GNOME, KDE, Windows and macOS. Today it does not: CLAUDE.md ("Clipboard and drag
and drop (M10)") says sash-wm passes the reader's pipe to the source client and "never
reads, writes or waits on a payload", and records the known limit "the clipboard is empty
once its source client closes". docs/plan.md ("Known limit: the clipboard empties when its
source closes") lists three options with none built. This report looks at how others do
it, works the options through against Sash's privacy and trust rules, and recommends one.
No code; nothing is built until the owner answers the questions at the end.

## 1. What Sash does today (sash-wm/src/data_device/mod.rs)

- `set_selection` (only from the keyboard-focused client) stores the `WlDataSource`; the
  selection is offered only to the focused client; `receive` checks focus, currency, the
  MIME type and the receive rate (16 per offer per second), then calls `source.send(mime,
  fd)` and drops sash-wm's copy of the fd. sash-wm never touches the bytes.
- `source_gone` (the source destroyed, or its client disconnected) ends the selection
  (`selection_cleared`, reason "source gone") and tells the focused client there is none.
- Two exceptions already exist: the X11 bridge (xwayland_clipboard.rs; Smithay's X11
  window manager moves X11 payloads through pipes inside sash-wm, without blocking), and
  `shell_set_selection` (the shell's image/png screenshot source becomes the selection
  without keyboard focus; the shell serves the bytes).
- While the session is locked the clipboard is offered to nobody (the locker holds the
  keyboard).

### The timing problem

A wl_data_source can only be asked for its data (`send`) while the source object and its
client are alive. When an app quits, its connection closes and every object it owned is
destroyed at once; there is no protocol event that says "about to go away, save your
data", and `xdg_toplevel` closing is no hint either (an app can keep its source with no
window, and an app can exit without closing a window first). By the time sash-wm runs
`source_gone`, there is nobody left to read from. Wayland has no equivalent of X11's
`CLIPBOARD_MANAGER` / `SAVE_TARGETS` or Windows' `WM_RENDERALLFORMATS` (below), and no
proposal for one has been merged in wayland-protocols (the GNOME bug that asked for a
"store" request in 2016 was never answered with a protocol, [GNOME 759626]).

So a keeper must read **eagerly**: when the selection is set, not when the source goes
away. Every keeper on Wayland does exactly that (mutter, Klipper, wl-clip-persist).

## 2. How others do it

| System | Who keeps the copy | When it reads | What it keeps | Caps | Password hints |
|---|---|---|---|---|---|
| GNOME (mutter) | the compositor itself, `MetaClipboardManager` | eagerly, on every owner change (async, cancelled by the next change) | **one** type: the most preferred of `text/plain;charset=utf-8` > `text/plain` > `image/svg+xml` > `image/png` > `image/webp` > `image/jpeg` > `image/gif` > `image/bmp` > `image/tiff` | text 4 MiB, images 200 MiB | none |
| KDE (Klipper in plasmashell) | a separate client with a clipboard-manager protocol (ext/wlr-data-control on Wayland) | eagerly, every change | its history entry (text, images, URLs); "Prevent empty clipboard" puts the last entry back when the clipboard empties | history size settings | skips entries offering `x-kde-passwordManagerHint` = `secret` (KeePassXC, Firefox, KWalletManager set it) |
| wl-clip-persist (sway, Hyprland users) | a separate client with ext/wlr-data-control | eagerly, every change; it then replaces the selection with its own copy | every offered type by default | none by default (`--selection-size-limit`); write timeout 3 s | users add a regex (`--all-mime-type-regex`) to skip KeePassXC's hint |
| cliphist, CopyQ, etc. | clients with data-control | eagerly | history | user set | CopyQ honours the KDE hint |
| X11 | a clipboard manager owning the `CLIPBOARD_MANAGER` selection | on app exit: the app (GTK's `gtk_clipboard_store`) asks the manager to `SAVE_TARGETS`, the manager reads while the app waits | the types the app lists | manager's choice | none in the spec |
| Windows | the system clipboard (win32k) | delayed rendering: when the owner is about to be destroyed, the system sends it `WM_RENDERALLFORMATS` and it must render every format before exiting | every format the app renders | none stated | `ExcludeClipboardContentFromMonitorProcessing`, `CanIncludeInClipboardHistory` formats keep it out of history and cloud sync |
| macOS | the pasteboard server (a system process) | lazily-provided data is asked from the app before it quits (AppKit's provider API) | what the app provides | none stated | `org.nspasteboard.ConcealedType` / `TransientType` (nspasteboard.org convention) keep it out of managers |

Notes:

- mutter: `src/core/meta-clipboard-manager.c`. `owner_changed_cb` picks the best type with
  `mimetype_match` over `supported_mimetypes`, starts `meta_selection_transfer_async` into
  a memory stream bounded by the type's cap, `transfer_cb` stores the bytes; when the owner
  later becomes NULL it creates a `MetaSelectionSourceMemory` with the saved bytes and
  takes the clipboard with it. It never reads on destruction (there is nothing to read
  from). It excludes `text/uri-list` and file lists by simply not listing them.
- KDE: the keeper is not KWin but Klipper, which needs data-control, the protocol
  CLAUDE.md refuses on purpose ("any holder reads everything copied").
- Windows and macOS both put the burden on the **app**, at exit, with an OS hook. Wayland
  has no such hook, which is why every Wayland keeper reads eagerly.
- Password managers on Linux mark copied secrets with the type
  `x-kde-passwordManagerHint` (value `secret`); its presence in the offered types is
  enough to see it without reading anything. They also clear the clipboard after a time
  (KeePassXC: 10 s by default) by setting a new empty selection; that still works with a
  keeper (a new selection replaces the kept copy). What a keeper must not do is keep a
  password after the password manager quits; that is the one case where persistence makes
  things worse than today.

## 3. Options for Sash

### a. sash-wm keeps a copy itself (mutter's design)

On every `set_selection`, sash-wm picks at most one text type and, when no text is
offered, one image type, creates a pipe, calls `source.send(mime, write_end)`, closes its
write end and reads the read end. When the source goes away and a complete copy exists,
sash-wm becomes the selection's source itself: the focused client gets an offer with the
kept type(s), and its `receive` gets the bytes written into its pipe by sash-wm.

- Reading: the read end is non-blocking and registered with calloop (a `Generic` source,
  as Smithay's X11 bridge already does inside sash-wm); each wake-up reads at most 64 KiB,
  so the main loop is never held, whatever the source does. A timer ends the read at a
  deadline. A worker thread is not needed (the work per wake-up is a bounded memcpy) and
  would add locking for nothing.
- Serving: the same in reverse: the reader's fd made non-blocking, written in 64 KiB
  steps on readiness, closed at the end or at a deadline; a reader that never reads costs
  one fd and the deadline, nothing more.
- Pros: no protocol, no new privileged client, nothing new reads everything copied (the
  compositor already sees every key typed); the swap from the dead source to the kept
  copy is atomic in one function (`source_gone`), so a paste right after the app quits
  works; lives as long as the session (survives the shell restarting, which happens at
  every update of sash-shell); the X11 bridge can reuse it (X11 apps' copies survive too);
  small (a few hundred lines in data_device plus tests).
- Cons: breaks M10's "sash-wm never reads, writes or waits on a payload" (a third
  exception, after X11 and screenshots); copied text (possibly a password from an app
  without the hint) lives in the compositor's memory until replaced; type choice and caps
  become policy; every copy now causes one transfer from the source even if nobody pastes
  (mutter does the same; for text it costs microseconds).
- Memory: at most one kept copy plus one read in flight: 2 x (4 MiB text or 32 MiB image)
  in the worst case, 0 when nothing is copied.
- CPU: a read per copy; a 10 MB transfer took 8 ms through a pipe in M10's measurement.
- Blocking risk: none if every fd is non-blocking and every read or write is bounded per
  wake-up and by a deadline (tests below prove a source that never writes, writes forever,
  or writes slowly, and a reader that never reads, leave the main loop's iteration time
  unchanged).

### b. The shell keeps the copy, through a narrow Sash protocol

sash-wm still never reads. On `set_selection` it creates the pipe, gives the write end to
the source and the read end to the shell (a new sash_shell_v1 event carrying the fd and a
generation number; no MIME name beyond the one chosen). The shell reads on a thread; when
done it hands sash-wm a standby wl_data_source of its own (`keep_selection(source,
generation)`), and when the original source goes away sash-wm swaps the standby in
(atomic, as in a). The shell serves pastes with sash-ui's existing clipboard code.

- Pros: M10's core rule holds (sash-wm passes fds, as it does today); the bytes live
  outside the compositor; sash-ui's transfer code already serves selections.
- Cons: a new privileged path that hands the shell every copy, eagerly: a narrow
  data-control, given to a process that also fetches over HTTPS (media covers) and is
  restarted at every update of itself (the kept copy is lost then); more effort (protocol
  version, shell reader, the standby source, its lifetime across shell restarts and
  locking); two processes to reason about for one feature. Privilege belongs to the
  connection's fd (Trust and spawning), so anything holding the shell's connection could
  read every copy.

### c. Eager on every set versus only at destruction

Only-at-destruction is impossible (section 1). Possible refinements of eager reading:

- Read only the types worth keeping (one text, else one image), never everything: bounds
  memory and keeps what a keeper holds narrow (mutter). Recommended.
- Skip the read when the source offers `x-kde-passwordManagerHint`: such a copy ends with
  its app, as today. Recommended.
- One read in flight; a new selection cancels the read in flight and starts its own.
  Plus a rate: at most 16 eager reads per second per client (the M10 receive rate's
  number); a source setting the selection faster is not a person copying, and its copies
  are not kept until it calms down.
- A read that does not reach end of file before the deadline, or goes over the cap, keeps
  nothing for that type (never a truncated copy). A text copy over the cap is not kept at
  all rather than cut.
- A copy is complete only if end of file arrived while the source was still alive. If the
  source goes away first, the partial bytes are dropped. (Known limit: a client that
  writes half and exits in the same instant can look complete if sash-wm sees the pipe's
  end of file before the disconnect; for text the transfer ends within milliseconds of
  the copy, long before a person closes the app.)

### d. A clipboard history

Not asked for. It would need a UI, a place to show and clear entries and, if it lives in
a client, data-control-like access. If wanted later it is its own investigation; off by
default would be the privacy-first answer. Nothing in a or b blocks it.

### e. Rejected

- Data-control (ext or wlr) for a keeper client: exactly what M10 refused.
- Apps keeping themselves alive to serve the clipboard (Windows-like, first-party only):
  covers only Sash's own apps, not Firefox or a terminal, which is where it matters.
- Writing the copy to disk to survive a crash or logout: never (copied secrets on disk).

### Options compared

| | a. sash-wm keeps | b. shell keeps | today |
|---|---|---|---|
| Paste after the app quits | yes, atomic | yes, atomic (standby source) | no |
| Who sees the bytes | the compositor (already sees all input) | the shell (networked, restarts on update) | only the reader |
| M10 "never reads a payload" | changed (third exception) | kept (fds only) | kept |
| New protocol | none | sash_shell_v1 event + request | none |
| Survives a shell restart | yes | no | n/a |
| X11 copies kept | yes (same code over the bridge's pipe) | yes, with more plumbing | no |
| Main-loop blocking | none (non-blocking, bounded, deadlines) | none in sash-wm | none |
| Memory worst case | 2 x cap in sash-wm | 2 x cap in the shell | 0 |
| Effort | small-medium | medium-large | 0 |

## 4. Particular cases

- **Password managers:** a source offering `x-kde-passwordManagerHint` is never read
  eagerly and never kept: it ends with its app, as today. Only the type's presence is
  checked (its value is a payload and is not read).
- **Lock screen:** the clipboard is offered to nobody while locked, as now. Two choices
  for the kept copy: keep it (as GNOME and Windows do, and as a live source's content is
  kept today) or drop it on lock. Recommended: keep, never offered while locked.
- **Session end and crashes:** memory only, never on disk; the buffer is zeroed when
  replaced, cleared, superseded or at exit (`fill(0)` followed by a compiler fence, no new
  crate; or the `zeroize` crate, which would need approval). The buffer is marked
  `MADV_DONTDUMP` (nix is a direct dependency already) so a core dump of sash-wm carries no
  copy. Known limit: it can be swapped out like any memory (no mlock).
- **X11 bridge:** an X11 app's CLIPBOARD set while it has the keyboard is read eagerly by
  the same code through `x11_send_selection` into sash-wm's own pipe; when the X owner
  goes away the kept copy becomes the selection. Wayland to X11: while an X11 window has
  the keyboard, the kept copy is announced to X as the window manager's, as a live
  Wayland source is today. PRIMARY is still never bridged.
- **Drag and drop:** unaffected (a drag needs a live source by design).
- **Several types:** only the chosen text type (offered back under the names the source
  offered among `text/plain;charset=utf-8` and `text/plain`, the same bytes), else one
  image type. `text/html` and other rich text are lost after the app quits (as on GNOME);
  pasting into a word processor then gives plain text. `text/uri-list` and
  `x-special/gnome-copied-files` are never kept: they are references to files, and a kept
  "cut" would let a paste move files after the app that cut them is gone (Files' cut is
  pasted once and must stay that way). A Files copy offers paths as text too; that text
  is kept, harmlessly.
- **Huge payloads:** over the cap nothing is kept for that type (a large image copied
  from a browser ends with the browser). The screenshot tool's PNG (the shell's source,
  which lives on) is kept like any other copy, so it survives a shell restart.
- **Rate limits:** the M10 limits all still apply to readers of the kept copy (16 live
  offers per client, 16 receives per offer per second); in addition at most 4 serving
  writes at a time (beyond, the reader's fd is closed at once, counted, logged at debug).
- **Debug recorder and logs:** new events `selection_kept` and `selection_not_kept` with
  a reason word only ("hint", "too big", "timeout", "no type", "rate", "source gone");
  never MIME names, sizes or bytes. Logs at debug level with the same words.

## 5. Recommendation

Option **a**: sash-wm reads one text type (else one image type) eagerly on every
selection, in the background of its main loop with non-blocking pipes, caps and
deadlines, and serves that copy itself once the source goes away. It is what GNOME does,
it needs no new protocol and no new process that sees every copy, it is atomic, and it
survives shell restarts. The price is a third, narrow exception to "sash-wm never reads a
payload", which the X11 bridge already broke in practice.

Constants (proposed):

| Constant | Value | Why |
|---|---|---|
| Text types, in order | `text/plain;charset=utf-8`, `text/plain`, `UTF8_STRING` | mutter's text list plus the X11 name Xwayland sources use |
| Image types, in order (only when no text type is offered) | `image/png`, `image/jpeg`, `image/webp`, `image/gif`, `image/bmp` | mutter's list without TIFF and SVG (SVG is a document that can name external resources) |
| Never read | any source offering `x-kde-passwordManagerHint`; `text/uri-list`, `x-special/gnome-copied-files` and every other type | secrets; file references |
| Text cap | 4 MiB | mutter |
| Image cap | 32 MiB | a 5120x1440 screenshot PNG fits; mutter's 200 MiB is too much for a compositor |
| Read deadline | 5 s from the send | a source that does not answer gives up its keeping, never the main loop |
| Write deadline per reader | 5 s | wl-clip-persist uses 3 s; same order |
| Bytes per wake-up | 64 KiB (read or write) | bounds the work per main-loop iteration |
| Reads in flight | 1 (a new selection cancels it) | mutter |
| Eager reads per client per second | 16 | the M10 receive rate's number |
| Serving writes at a time | 4 | bounds fds and memory traffic |

What it would change in CLAUDE.md (the owner's wording to decide; quoted as it stands):

- "Transfers go through client pipes: a receive request's fd is passed to the source
  client's send event and sash-wm closes its copy. sash-wm never reads, writes or waits on
  a payload and never blocks on one." becomes: except the clipboard keeper, which reads
  one text type (else one image type) of each selection eagerly and serves it after the
  source has gone, never blocking (non-blocking pipes, the caps and deadlines above).
- "The selection survives its source losing focus. It ends when replaced, cleared, or when
  its source is destroyed or its client disconnects; then the focused client is told there
  is no selection." becomes: when its source is destroyed or its client disconnects, the
  kept copy takes its place if one is complete; otherwise it ends as before.
- "Known limit (owner, after M10): the clipboard is empty once its source client closes
  (sash-wm keeps no copy; it never reads payloads). The options are in docs/plan.md and
  docs/DEBUG.md; none is built." is replaced by the keeper's rule and its limits (rich text
  and files not kept, password-hinted copies not kept, images over 32 MiB not kept).
- "Debug recorder (owner, M10): `selection_set`, `selection_cleared`, `dnd_start`,
  `dnd_drop` and `dnd_cancel` events with window ids and the action only" gains
  `selection_kept` and `selection_not_kept` with a reason word.
- Unchanged: the focus rules, no data-control, no primary selection, the lock rule ("the
  clipboard is offered to nobody"), the M10 limits, the X11 rules (the bridge's pipe is
  read by the keeper for CLIPBOARD only).

Test plan (headless harness, sash-wm/src/tests/clipboard.rs and clipboard_props.rs):

- Copy text, the source client disconnects, another focused client pastes the same bytes;
  for both offered text names; an image-only source kept as image/png; a source with text
  and an image keeps the text only.
- Not kept: a source with `x-kde-passwordManagerHint`; only `text/uri-list` /
  `x-special/gnome-copied-files`; text over 4 MiB and images over 32 MiB (the clipboard
  ends with the source, as today); a source that never writes (deadline, fake clock); a
  source that writes forever (cap); a source that dies mid-write (partial dropped).
- Replacing: a new selection cancels the read in flight and drops the old copy (the old
  buffer is zeroed: checked through a test hook); clear by the focused client drops it;
  a source setting the selection 1000 times a second keeps the main loop's iteration time
  at the dispatch timeout and at most 16 reads a second start.
- Serving: the focus rule and the receive rate apply to the kept copy; a reader that never
  reads is cut at 5 s; a fifth concurrent reader gets end of file; event-loop latency
  measured during a 32 MiB serve (as M10 measured the 10 MB paste).
- Lock: nothing offered while locked; after unlock the kept copy is offered to the focused
  client.
- X11: an X11 copy survives the X app exiting (xwayland tests); a kept Wayland copy is
  announced to X only while an X11 window has the keyboard.
- Property tests: random sequences of sets, clears, disconnects, focus changes and locks
  keep the M10 invariants (one selection, offered only to the focused client) and never
  leave a kept copy after a clear.
- Leak tests: the M10 marker test extended: a marker in kept text and in a kept image's
  bytes is in no recorder bundle file, screenshot or log, and the new recorder events
  carry no MIME name or size.

## 6. Questions for the owner

1. Option a (sash-wm keeps the copy) or b (the shell keeps it through a narrow protocol)?
   Recommended: **a**.
2. Which types? Recommended: one text type, else one image type (the lists above); no
   rich text, no file lists.
3. Caps: text 4 MiB, images 32 MiB? Recommended: **yes**.
4. Password-hinted copies (`x-kde-passwordManagerHint`) end with their app, as today?
   Recommended: **yes**.
5. Keep the copy across the lock screen (never offered while locked)? Recommended:
   **keep**.
6. A setting to turn keeping off? It would be a new key on the closed list.
   Recommended: **no setting** (GNOME has none; the hint covers password managers).
7. Zeroing: `fill(0)` with a compiler fence and no new crate, or approve `zeroize`?
   Recommended: **no new crate**.
8. Clipboard history: not now (its own investigation if wanted). Recommended: **not now**.

## Sources

- mutter, `src/core/meta-clipboard-manager.c`:
  https://gitlab.gnome.org/GNOME/mutter/-/blob/main/src/core/meta-clipboard-manager.c
  (read through the GitHub mirror,
  https://raw.githubusercontent.com/GNOME/mutter/main/src/core/meta-clipboard-manager.c)
- [GNOME 759626] "Clipboard (copy-and-paste) Wayland→Wayland or Wayland→X11 from closed
  applications is broken":
  https://lists.freedesktop.org/archives/wayland-bugs/2016-May/008267.html
- KDE's clipboard-manager protocol discussion: https://phabricator.kde.org/T4449
- Klipper, `klipper/klipper.cpp` in plasma-workspace (password hint, "Do not insert secret
  data into history"): https://invent.kde.org/plasma/plasma-workspace/-/blob/master/klipper/klipper.cpp
  and https://phabricator.kde.org/D12539 ; KDE bug 508326:
  https://bugs.kde.org/show_bug.cgi?id=508326
- KDE bug 449909, copies from Xwayland apps lost on exit:
  https://bugs.kde.org/show_bug.cgi?id=449909
- wl-clip-persist: https://github.com/Linus789/wl-clip-persist
- ext-data-control-v1: https://wayland.app/protocols/ext-data-control-v1
- freedesktop ClipboardManager specification (CLIPBOARD_MANAGER, SAVE_TARGETS):
  https://www.freedesktop.org/wiki/ClipboardManager/
- Windows `WM_RENDERALLFORMATS`:
  https://learn.microsoft.com/en-us/windows/win32/dataxchg/wm-renderallformats ;
  clipboard formats for history and cloud exclusion:
  https://learn.microsoft.com/en-us/windows/win32/dataxchg/clipboard-formats
- macOS pasteboard conventions (ConcealedType, TransientType): http://nspasteboard.org/ ;
  NSPasteboardItemDataProvider:
  https://developer.apple.com/documentation/appkit/nspasteboarditemdataprovider
- Password manager hint adoption: https://github.com/gopasspw/gopass/issues/2611 ,
  https://bugzilla.mozilla.org/show_bug.cgi?id=1701974
