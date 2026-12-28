<!-- SPDX-License-Identifier: Apache-2.0 -->

# Privileged clients

Rules: CLAUDE.md, "Trust and spawning (M13a, owner)". Built in M13a: the mechanism
only. No real privileged protocol exists yet; the tests use a stand-in.

## What is privileged

Layer-shell, session lock, virtual keyboard, input method and screen capture.
Layer-shell (M13b) and the session lock (L1, 2026-12-14: ext-session-lock-v1, the
shell's role only) are built; the rest are not. Their globals are advertised only to privileged connections; every
other client does not see them in its registry, and a bind by a guessed name is a
protocol error for that client only. Idle-inhibit is open to every client.

Idle (owner, 2026-12-16, "Power"): zwp_idle_inhibit_manager_v1 is offered to every
client; an inhibitor counts only while its surface belongs to a shown window (mapped,
not minimized, the session not locked), so a hidden or background client cannot keep
the screen on. ext-idle-notify-v1 is deliberately not offered to anyone: it would tell
any app when the user is away, and nothing Sash ships needs it (sash-wm keeps the
idle clock itself and tells the shell through sash_shell_v1's `lock` and `sleep`).

## How a first-party client is started

1. sash-wm creates a connected socket pair.
2. Its own end becomes a client marked privileged, with the program's file name and
   process id (for logs only).
3. The program is started with the other end as `WAYLAND_SOCKET` (the descriptor is
   inherited only by that program: it is made inheritable in the child, after the fork,
   never in sash-wm, and sash-wm closes its copy once the program runs) and
   `WAYLAND_DISPLAY` set to sash-wm's public socket. An app is started on a thread, and
   may first wait up to 250 ms to be put in a control group of its own by the user's
   systemd, which the shell asks (owner, 2026-12-23, "Keep the desktop smooth"): the shell
   gets a pidfd of it for that, which gives it nothing it could not do to a process of
   the same user already.
4. The client library (libwayland, or wayland-client in Rust) uses `WAYLAND_SOCKET`,
   removes it from the environment and marks the descriptor close-on-exec. A child the
   program starts can therefore only connect through the public socket, unprivileged.

The socket is the proof. A process id, an executable path, an app id, a title or a
layer namespace never grants anything: a process running the same binary that connects
to the public socket is an ordinary client.

The privilege ends when the connection closes. Restarting a client means a new start
by sash-wm, with a new socket pair.

## Who holds the privilege

Privilege belongs to the connection's file descriptor, and so to whoever holds it.
A privileged program can hand its descriptor to another process (by passing it over a
socket, or by letting a child inherit it on purpose), and that process can then speak
on the privileged connection. sash-wm cannot tell the difference and does not try.
Therefore:

- Only trusted code is ever spawned. The programs sash-wm may start are a fixed list
  of absolute paths owned by root, compiled into sash-wm. A program is never looked
  up in `PATH` and never taken from the environment or a file. (The list is added in
  M16 with the first program, the dock and the launcher.) The list today, with the
  role each gets: /usr/bin/sash-shell (the shell: layer-shell, the window list,
  sash_shell_v1, reading the settings, changing the appearance only (quick settings'
  Dark mode, owner 2026-12-13), blur; it sends sash_software_v1's `open`, below, and
  asks Settings for a page with `settings.page` (owner, 2026-12-22 and 2026-12-23): one
  name of a fixed list of Settings' pages, or `wallpaper` (2026-12-25: the part of the
  Appearance page where it is chosen), anything else refused, from the shell only,
  refused while locked, passed to Settings only, kept at most 13 s while that starts,
  never stored or logged; tested by tests::settings_page), /usr/bin/sash-settings (Settings: the settings
  protocol, the only one that may change any setting, blur; owner 2026-12-16: it
  sends sash_software_v1's `open`, below),
  /usr/bin/sash-files (Files, owner 2026-12-13: reading the settings and blur; owner
  2026-12-16: it also gets sash_files_v1's events, the folders the shell opens in it
  when Files is the default app for folders: an absolute path of at most 4096 bytes, at
  most 16 waiting while Files starts, sent by the shell and (2026-12-26: the folder it is
  in, and folders named in its text) the Terminal only (Files' own requests are ignored); sash-wm never opens, logs or records them; tested by tests::files_open and
  `files_paths_never_reach_a_bundle`), /usr/bin/sash-software (Software, owner 2026-12-14: the same role as Files; owner
  2026-12-16: it also gets sash_software_v1's events, the places Settings and the shell open it at:
  exactly "updates" or a Flatpak app id by Software's own rule (3 to 255 bytes of
  `[A-Za-z0-9._-]`, a letter first, at least three non-empty parts), anything else
  ignored; at most 16 waiting while Software starts; sent by Settings and
  (owner, 2026-12-23: the launcher's row for an app of the store) the shell only, never
  while locked (Software's own requests are ignored); the protocol is seen by Settings,
  the shell and Software only;
  sash-wm never logs or records a place; tested by tests::software_open),
  /usr/bin/sash-text-editor (Text Editor, owner 2026-12-14: the same role as Files; it
  also gets sash_text_editor_v1's events, the paths the shell, Files and (2026-12-26) the
  Terminal send; version 2 adds a line and a column, numbers passed on unread; the
  Terminal's `start` is ignored),
  /usr/bin/sash-gallery (Gallery, owner 2026-12-15: the same role as Files, and it may
  set exactly one setting, `wallpaper` ("Set as wallpaper"; sash-wm validates the value
  as for Settings: an absolute .png, .jpg, .jpeg or .svg path, never opened by
  sash-wm); every other key is refused, tested by
  `gallery_reads_the_settings_and_may_set_only_the_wallpaper`. It also gets
  sash_gallery_v1's events: the pictures the shell and Files send, an absolute path of
  at most 4096 bytes, at most 16 waiting while Gallery starts; sash-wm never opens, logs
  or records them; sash_shell_v1 version 8 adds `start_gallery`, a request with no
  path), /usr/bin/sash-system-monitor (System monitor, owner 2026-12-15: the same role as
  Files, and sash_system_monitor_v1, below; started by the shell's
  `start_system_monitor` (sash_shell_v1 version 9) or the global keybind
  Ctrl+Shift+Escape: a second start brings its window forward),
  /usr/bin/sash-calculator (Calculator, owner 2026-12-15: the same role as Files;
  started by the shell's `start_calculator` (sash_shell_v1 version 11, a request with
  no argument): a second start brings its window forward; tested by
  `the_calculator_reads_the_settings_and_blurs_and_nothing_more` and
  `the_calculator_started_for_real_reads_settings_and_its_apps_get_nothing`),
  /usr/bin/sash-calendar (Calendar, owner 2026-12-22: the same role as Files; started by
  the shell's `start_calendar` (sash_shell_v1 version 26, a request with no argument): a
  second start brings its window forward; tested by
  `calendar_reads_the_settings_and_blurs_and_nothing_more` and
  `calendar_started_for_real_reads_settings_and_its_apps_get_nothing`),
  /usr/bin/sash-terminal (Terminal, owner 2026-12-26: the same role as Files; started by the
  shell's `start_terminal` (sash_shell_v1 version 30, a request with no argument) or the
  global keybind mod+Return. The shell it runs gets an environment and descriptors of its
  own: no privileged connection, only its terminal as 0, 1 and 2; what runs in it is an
  ordinary client. Beside Files' role it may send sash_files_v1's `open` and
  sash_text_editor_v1's `open` and `open_at`: only on the user's own click or key on a path
  that is there, never because a program printed it; tested by `it_inherits_no_descriptor_and_no_secret_variable` and sash-wm's
  `terminal` tests),
  /usr/bin/sash-greeter (the login screen, owner 2026-12-16: in `sash-wm --greeter`
  only, below; layer-shell and the few settings listed there), a terminal for recovery
  (/usr/bin/foot or x-terminal-emulator, unprivileged; never in greeter mode), and the
  screen reader /usr/bin/orca (owner, 2026-12-20, accessibility A2: unprivileged like the
  terminal, the dock's clean environment, its own session; only while
  `accessibility.screen_reader` is on and sash-wm runs the session, never in greeter mode
  or nested; stopped by its own pidfd). Its keys reach it through the shell's
  org.freedesktop.a11y.KeyboardMonitor, served only to the bus connection whose ProcessFD
  names the process sash-wm started (sash-wm hands the shell that pidfd); see docs/plan.md
  ("Accessibility A2, as built").
- When a session sash-wm runs ends, it runs /usr/bin/systemctl (root-owned, checked like the
  list; a clean environment, no connection, fixed arguments) to stop the user's
  sash-session.target (owner, 2026-12-27; sash-wm/src/session_end.rs).
- The firewall switch (owner, 2026-12-28): Settings asks systemd, on the system bus, to enable and
  start or disable and stop one of three fixed names (ufw.service, firewalld.service,
  sash-firewall.service), and to start sash-ufw.service. polkit asks for the password through Sash's
  agent. No code of Sash's runs as root: the units run fixed commands of nft and ufw, and nothing
  Settings says beyond the name reaches them. A program of the user's could ask for the same, and
  would meet the same prompt (docs/firewall-investigation.md, part 4).
- More than one copy (owner, 2026-12-16): every app above but Settings may run as
  several processes, each with its own privileged connection of the app's role (the
  same small role; nothing more is granted to a second copy). The start_* requests
  still start a program only when none of its role runs; sash_shell_v1 version 13 adds
  `start_new(app)`, an enum naming one of Sash's own apps (never a path or a string),
  which starts another copy from the same fixed list. Settings never gets a second
  copy (start_new for it is start_settings). At most 16 copies of one app run at once
  (`MAX_INSTANCES`); a start beyond it is refused and logged (warn). A path relayed by
  sash_files_v1, sash_text_editor_v1, sash_gallery_v1 or sash_software_v1 goes to the copy whose window
  was focused most recently (else the copy that bound last); what waits for an app is
  dropped only when its last copy goes away. sash_system_monitor_v1 already sends every
  event to every binding. Version 13 also adds the `press_modifiers` event: the
  modifier keys (Shift, Ctrl, Alt) held at a pointer press, sent to the shell only,
  only for a press about to reach one of the shell's own surfaces (its surfaces never
  take the keyboard, so wl_keyboard cannot tell it about a Shift+click on the dock);
  no key identity and nothing about presses elsewhere. Tested by
  tests::new_instances.
- sash-wm never turns a descriptor it receives in a request into a connection. A
  privileged client that passes its own connection's descriptor to a request taking
  an fd gains nothing: `wl_shm.create_pool` fails to map it (a protocol error for
  that client), and `wl_data_offer.receive` hands it to the selection's source like
  any pipe, which can then write on the privileged connection. A first-party client
  must never do that; the test `a_privileged_clients_own_descriptor_never_becomes_a_connection`
  shows both paths and that no connection is added.
- The file dialog (owner, 2026-12-17; step C1): `sash_shell_v1.start_file_chooser`
  (version 19, the shell only) takes a socket and hands it, as an inherited descriptor,
  only to /usr/bin/sash-files started from the fixed list in the dialog role; sash-wm
  checks that it is a socket and never reads, keeps or connects it (its copy is closed
  after the spawn; refused ones are closed at once). It is the dialog's line to the
  shell, not a Wayland connection: the dialog's Wayland connection is its own
  privileged socket, made by sash-wm as for every started program. The dialog role
  (`Role::FileChooser`) may read the settings and ask for blur, nothing else; it is not
  one of Files' copies, so it gets no sash_files_v1 and no paths. Tested by
  tests::file_chooser.
- The dock menu's window pictures (owner, 2026-12-18; mockup 52): `sash_shell_v1`
  version 20, the shell only (the interface is privileged). `set_menu_preview(surface,
  window, slot)` makes sash-wm draw that window's live picture under one of the shell's
  own shown layer surfaces or popups (any other surface is ignored; another client's
  cannot even be named on the shell's connection), fitted into the slot (clamped like the switcher's rectangles); at most 4 at
  a time, a 0 size removes one, `clear_menu_previews` removes all. No window's pixels
  ever reach the shell: sash-wm only answers `menu_preview_placed` with the rectangle it
  draws in. Nothing is drawn while the session is locked, and locking, the window
  closing, the surface going away or the shell's object being destroyed forgets them.
  `show_app_windows(window)` opens the window switcher on that window's app's windows
  (what the switcher and the workspace switcher already show to the user), ignored while locked, during a drag,
  while a switcher is open or for an unknown window. Titles stay client text on both
  sides: never logged or recorded. Tested by tests::menu_previews and
  tests::shell_app::the_dock_menu_pins_moves_and_handles_several_windows.
- The screenshot tool's windows (owner, 2026-12-19; mockup 56): `sash_shell_v1` version
  21, the shell only. `screenshot_window(identifier, rect)` comes only with Print's own
  picture (id 0, kind region), one per window drawn on the shown workspace, at most 64,
  its frame in picture pixels: the shell already sees those windows in the picture and
  knows their identifiers from the window list, so nothing new is revealed; never for a
  portal's request and never while locked. `take_window_screenshot(id, identifier)` is
  `take_screenshot`'s window kind for a named window: refused while locked, for an
  unknown identifier or a window not shown; pictures still go only to the shell as a
  sealed memfd and are never logged or recorded. Tested by tests::screenshots.
- The file dialog's X11 parent (owner, 2026-12-18; step C3): the shell names it from
  the portal's `parent_window`, which comes from the asking app, and sash-wm cannot tell
  which app an X11 window belongs to. So the `x11_parent` of `start_file_chooser` is kept
  only when that X11 window is the focused toplevel when the request arrives (the window
  with the keyboard, or the layout's focused window while the keyboard is on no window);
  otherwise the dialog has no parent and opens centred. An app can thus only put a dialog
  over the window the user is using. Tested by
  tests::file_chooser::an_x11_parent_is_kept_only_while_it_is_focused.
- What the dialog may do on disk (step C3): it lists folders as the user, and makes a
  folder only when the user asks (New folder). It never makes, opens or writes the file
  it answers with (the app does) and answers only file:// URIs of what the user chose.

Cost (recorded by the owner): no third-party bars, launchers or wallpaper tools.

## The login screen: `sash-wm --greeter` (owner, 2026-12-16; sash-dm, 2026-12-23)

Sash's own display manager, sash-dm (root), does PAM, the logind session and the switch
to the user; it starts `sash-wm --greeter --backend drm` as its own unprivileged user. In
that mode:

- The daemon's socket: sash-dm leaves one end of a socket pair open in sash-wm and names
  its number in `SASH_DM_FD`. sash-wm takes it before it starts a thread, a program or a
  backend: a plain number above 2 that is an open socket, close-on-exec at once, the
  variable removed; anything else (or, on DRM, no variable) and sash-wm ends before it
  touches the display. sash-wm never reads or writes the socket and never makes a Wayland
  connection of it. Only sash-greeter gets it, on every start, again as `SASH_DM_FD`:
  close-on-exec is lifted in that child alone, after the fork, so no other program can
  inherit it. Outside greeter mode the variable is dropped and the descriptor ignored.
  Tested by `the_daemons_descriptor_is_checked`,
  `the_variable_is_taken_in_greeter_mode_and_ignored_outside_it` and
  `only_the_greeter_gets_the_daemons_socket_on_every_start`.
- sash-wm starts exactly one program, /usr/bin/sash-greeter, from the fixed list, with
  the role `Greeter`: it sees layer-shell (its surfaces) and the settings, and nothing
  else privileged (no sash_shell_v1, so it cannot start Settings, Files or a terminal; no
  window list, no session lock, no blur). Tested by
  `the_greeter_sees_layer_shell_and_nothing_else_privileged`.
- No sash-shell, no Settings or other app, no recovery terminal (a terminal running as
  the login screen's user before anyone logged in would be a hole), no autostart
  (SASH_LOGIN is never set).
- Every keybind is off except the VT switch (and quit in debug builds); every mouse
  binding is off; the debug recorder records no key. Tested by
  `every_keybind_and_mouse_binding_is_off`.
- No settings file is read or written, the kept display modes included (the defaults are
  used; `settings.path` stays unset).
- What sash-greeter may set, for the user chosen (`greeter::may_set`; owner, 2026-12-22
  and 2026-12-23): `keyboard.layout`, `keyboard.variant`, `keyboard.repeat_delay`,
  `keyboard.repeat_rate`, `cursor.size`, `pointer.speed`, `pointer.acceleration`,
  `pointer.natural_scrolling`, `pointer.tap_to_click`, `effects.animations`,
  `night_light`, `night_light.from`, `night_light.to`, `night_light.warmth`,
  `monitors.primary`, and `monitor.<connector>.scale`, `.transform` and `.position` of a
  connected real display. Checked as from Settings, kept in memory only, and back to the
  defaults when sash-greeter starts again. No mode, brightness or other key. Tested by
  `what_the_login_screen_may_set` and
  `the_greeters_other_keys_and_bad_values_are_refused`.
- The debug-only synthetic input socket is not opened in greeter mode, even in a debug
  build; release builds have neither it nor `--exit-after` (tools/check-release.sh).
- sash-greeter must exit with 0 only after the daemon accepted the login; sash-wm then
  exits, leaving the display for the session, and the daemon starts that as the user. Any
  other exit starts sash-greeter again with the shell's backoff; 5 starts in 60 s and
  sash-wm exits with an error. When the daemon's end of the socket closes, sash-greeter
  is not started again and sash-wm ends without an error. Every way out but the first
  restores the console.
- What users share with it (`/var/lib/sash/greeter/<uid>/`: the picture, the keyboard
  layout and, since 2026-12-23, `look`; crate::login_look) is another user's writing to it.
  Taken only from a folder and a regular file owned by that uid that nobody else may write,
  never through a link (`O_NOFOLLOW`, checked again on the open file), `look` up to 8 KiB.
  Each line is checked by itself against the values its key can have; one that does not
  read costs only that value. A user can therefore change how the login screen looks once
  they are chosen, within what the lock screen's settings allow, and nothing else: no
  path, name, command or text of theirs is taken from it. In the other direction the file
  is readable by everyone on the computer: it holds which widgets, cities and display
  connectors a user has and how their pointer, keys and night light are set; never a path,
  a name, a notification or the wallpaper's file. Neither side logs any of it.
- It may set only the settings a user's look needs (sash-wm's list, greeter.rs), checked
  and never saved there. A refusal changes nothing on the login screen.
- On the system bus it reads AccountsService (pictures), NetworkManager (whether Wi-Fi is
  connected; network names are read with it and dropped) and logind (back from sleep: the
  password view). It asks none of them to change anything; Sleep, Restart and Power off go
  through /usr/bin/systemctl.
- What the greeter handles is client text, never logged or recorded: user names, the
  password (a `Secret`, wiped when dropped, written to the daemon's socket from a buffer
  that is wiped too), PAM's messages and the daemon's error descriptions. The test
  `nothing_typed_or_named_is_printed` runs a whole conversation with marker strings in
  a child process and reads all of its output.

## The display manager: sash-dm (owner, 2026-12-23)

The only code of Sash's that runs as root (docs/sash-dm.md, with the threat model).

- It trusts nothing the login screen says: a user name is checked against the accounts, a
  session is the name of a root-owned file it reads itself, and no command, path or
  environment is ever taken from it. Tested by `who_is_let_in`, `only_listed_sessions` and
  `what_may_not_come_now`.
- PAM runs only in worker processes, one per attempt; the process systemd started relays.
- What it starts gets no descriptor but its standard ones (the login screen: also its
  socket), no root id, and an environment built from nothing. Tested by
  `a_started_program_inherits_only_what_it_should` and `never_as_root`.
- It starts only root-owned programs by absolute path for itself: /usr/bin/sash-wm for the
  login screen. A session's command comes from its file and runs as the user.
- Nothing of a login screen outlives it for the next one: `only_that_users_processes_end`,
  `a_process_is_killed_only_as_that_users`, `only_the_last_choices_stay` (sash-dm,
  cleanup.rs).
- Its tree is libc and nix (tools/check-deps.sh).

## The System monitor's protocol (owner, 2026-12-15)

sash_system_monitor_v1 is offered only to the System monitor's connection (role
`SystemMonitor`); every other client, privileged or not, neither sees it nor can bind
it (a guessed bind is a protocol error for that client only). It has no request but
`destroy`; it tells the monitor which apps stopped answering:

- While at least one binding is alive, sash-wm pings every client with a mapped window
  (xdg_wm_base.ping) every 2 s (`PING_EVERY`); with no binding there is no timer and
  nothing is pinged.
- A client whose oldest unanswered ping is 5 s old (`SILENT_AFTER`) is sent once as
  `not_responding(pid, silent ms)`; a late pong, its last window closing or its
  disconnecting sends `responding(pid)`. A new binding hears at once who is silent.
- Only a process id is sent: never a title, an app id or a path. The pid of a
  privileged client is the one sash-wm started; of any other, its socket's
  credentials; an unknown pid, zero or sash-wm's own is never sent.
- A silent client is never disconnected (Smithay's `unresponsive` is never called).
  Ending it is the monitor's own signal, to the user's own processes only.
- Nothing per client is logged beyond debug-level counts.


## What is logged

| When | Log (info) | Recorder event (debug-record builds) |
|---|---|---|
| a privileged client is started | `started a privileged client` with program and pid | `client_spawned` (program file name, pid) |
| its connection closes | `privileged connection closed` with program and pid | `privileged_closed` (program, pid) |
| the process exits | `privileged client exited` with its status (debug) | none |
| the start fails | the error is returned to the caller, nothing is added | none |

No arguments and no environment are logged or recorded.

## Resource limits (every client)

Constants in `sash-wm/src/limits.rs`, each logged when hit:

| Limit | Value | When hit | Log |
|---|---|---|---|
| open connections on the public socket | 256 | the new connection is closed at once | warn on the first refusal, debug after; info with the count when accepting again |
| global binds per connection | 1024 | the client is disconnected with `wl_display.error` no_memory | warn |
| unread events per client, beyond the socket's own buffer | 1 MiB (was wayland-backend's 4096 until 2026-12-17; set through wayland-server's `libwayland_1_23` feature, no new crate; docs/plan.md, "Stability fixes") | the library cuts the client off | warn (`client cut off`, with who it was, the bytes it left unread and the events sent to it in the last 2 s by kind): sash-wm keeps a duplicate of each connection and sees the client's end still open |

The cut-off log also fires for a client that sent malformed data, which the library
ends the same way. Objects a live connection creates other than binds (surfaces,
buffers, regions) are not counted: wayland-backend 0.3 has no hook for it. They are
freed when the connection closes. Privileged connections count toward the bind and
event limits, not toward the connection cap.

## Tests

`sash-wm/src/tests/trust.rs` runs real processes: the test binary starts itself as the
helper (`helper_process`), through the spawner or directly. The stand-in privileged
global (`trust::stand_in`, interface ext_foreign_toplevel_list_v1, listing nothing)
exists only in test builds; tools/check-release.sh proves it is in the test binary and
in no sash-wm binary.
