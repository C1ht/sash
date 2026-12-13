<!-- SPDX-License-Identifier: Apache-2.0 -->
# The tray: investigation (2026-12-13)

The owner asked for the dock's tray as drawn in the mockup 09 (the bottom dock
close-up, 2026-12-12). CLAUDE.md (M17, D-Bus): "The tray gets its own trust
investigation." This is that investigation: nothing is built. Decisions for the
owner are in section 9.

## 1. What the mockup draws

The dock's right zone, between the minimized windows and the network glyph:

- A capsule 34 high, radius 13, fill white 8%, padding 0 8, gap 8 (docs/design.md
  already has these values, "PANELS").
- In it, first an up-chevron 13 px (stroke 2.4, white 62%), then three app icons at
  21 px (the mockup uses Discord, Telegram and a blue round icon as examples: in use
  each app supplies its own). 8 + 13 + 8 + 3 x 21 + 2 x 8 + 8 = 116, the width the
  mockup measures ("116 tray").
- docs/design.md: the capsule shows only when there are tray items.

The mockup does not say what the chevron does. The likely reading: it opens the
items that do not fit in the capsule (section 6).

## 2. The protocol

Tray icons on Linux desktops without X11 go through **StatusNotifierItem** (SNI)
over the session bus, with menus through **com.canonical.dbusmenu**. (The older
XEmbed tray is X11 only; Sash has no X11.) Apps reach it through Qt's
QSystemTrayIcon, libayatana-appindicator (GTK apps, Electron) and KDE's
KStatusNotifierItem.

Sources, read on 2026-12-13: the freedesktop draft (version 0.1, "Publication Date:
TBD"), https://specifications.freedesktop.org/status-notifier-item/latest/ ; KDE's
interface XML (kstatusnotifieritem, src/org.kde.StatusNotifierItem.xml and
src/org.kde.StatusNotifierWatcher.xml); a mirror of the dbusmenu XML (gnustep
libs-dbuskit, Bundles/DBusMenu/com.canonical.dbusmenu.xml; the upstream copies
could not be fetched, so it is not checked against upstream).

Three roles:

| Role | What it is | Who in Sash |
|---|---|---|
| Watcher | one per session: keeps the list of items, tells hosts | sash-shell (no one else in a Sash session provides it) |
| Host | shows the items | sash-shell (the dock) |
| Item | one per tray icon, in the app | apps |

**Watcher** (methods RegisterStatusNotifierItem(s), RegisterStatusNotifierHost(s);
properties RegisteredStatusNotifierItems (as), IsStatusNotifierHostRegistered (b),
ProtocolVersion (i); signals StatusNotifierItemRegistered(s),
StatusNotifierItemUnregistered(s), StatusNotifierHostRegistered(), and in KDE's XML
StatusNotifierHostUnregistered()).

- The name: the draft says org.freedesktop.StatusNotifierWatcher; KDE's XML uses
  org.kde.StatusNotifierWatcher. What apps look for in practice is
  org.kde.StatusNotifierWatcher (from memory: Qt, libayatana-appindicator and
  Electron use the KDE name; to verify with a real app in the VM). Proposal: serve
  both names, asked for without replacing another owner (as for notifications).
- RegisterStatusNotifierItem: the draft says the argument is the item's bus name.
  libayatana-appindicator passes an object path instead and means its own connection
  (from memory; other hosts accept both). Proposal: accept both, and take the
  service from the caller's unique name when an object path is given, so an app can
  only register its own items.
- An item leaves when its connection leaves the bus (NameOwnerChanged).

**Item** (at the object StatusNotifierItem, usually /StatusNotifierItem).

| Property | Type | Use in Sash |
|---|---|---|
| Id | s | not unique (Electron apps all send the same one, from memory): items are keyed by bus name and path |
| Title | s | the accessible name (client text) |
| Category | s | not used (ApplicationStatus, Communications, SystemServices, Hardware) |
| Status | s | Passive, Active, NeedsAttention (section 5) |
| IconName, AttentionIconName, OverlayIconName | s | theme names through the existing lookup |
| IconPixmap, AttentionIconPixmap, OverlayIconPixmap | a(iiay) | ARGB32 in network byte order (big-endian), several sizes; checked (section 4) |
| AttentionMovieName | s | not used (a name or "a full path") |
| ToolTip | (sa(iiay)ss) | not shown (sash-ui has no tooltips; known limit); its text may hold HTML (not parsed) |
| ItemIsMenu | b | a left click opens the menu instead of Activate |
| Menu | o | the item's dbusmenu object |
| WindowId | u (i in KDE's XML) | not used (an X11 id) |
| IconThemePath | s, KDE only | not used: a file path (icons come only from /usr/share/icons and /usr/share/pixmaps; known limit) |

Methods: Activate(x, y) (left click), SecondaryActivate(x, y) (middle click),
ContextMenu(x, y) (the app draws its own menu: not usable on Wayland, where an app
cannot place a popup on the dock), Scroll(delta, orientation) ("horizontal" or
"vertical"). KDE's XML adds **ProvideXdgActivationToken(s)** (no description in the
XML): the host hands the app an activation token before Activate, so the window it
raises can take focus (Sash only lets windows started by the user take focus).

Signals: NewTitle, NewIcon, NewAttentionIcon, NewOverlayIcon, NewToolTip (no
arguments: the host reads the property again), NewStatus(s), and in KDE's XML
NewMenu.

**dbusmenu** (com.canonical.dbusmenu): GetLayout(parentId i, recursionDepth i,
propertyNames as) -> (revision u, layout (ia{sv}av)); GetGroupProperties(ids ai,
propertyNames as) -> a(ia{sv}); Event(id i, eventId s, data v, timestamp u) with
"clicked" and "hovered"; AboutToShow(id i) -> needUpdate b; signals
ItemsPropertiesUpdated, LayoutUpdated(revision u, parent i),
ItemActivationRequested(id i, timestamp u); properties Version (u), Status (s).
Item properties: type ("standard" or "separator"), label (s; "_" marks an access
key, "__" is an underscore), enabled (b), visible (b), icon-name (s), icon-data
(PNG bytes), shortcut (aas), toggle-type ("checkmark", "radio", ""), toggle-state
(i: 0 off, 1 on, else indeterminate), children-display ("submenu"). Only values that
differ from the default are sent.

## 3. Trust (the investigation CLAUDE.md asks for)

Neither the draft nor KDE's XML says anything about trust: **any program on the
session bus can register a tray item**, with any title and icon, and the watcher has
no way to tell apps apart beyond their bus connection. Sash cannot know whether an
item really belongs to the app it shows.

| Risk | What could happen | Proposal |
|---|---|---|
| Impersonation | a program shows Firefox's icon and title; its menu says "Update Firefox" | the menu is the app's own text; the tray never claims to know who the app is. Known limit, stated in docs/trust.md. Items cannot reach anything a session program cannot already do (it can already open windows) |
| Flooding | thousands of items, or an item changing its icon in a loop | caps: items per connection, items in total, re-reads per second per item (section 4); beyond them refused and counted, not logged by content |
| Hostile data | huge pixmaps, a pixmap whose length does not match, a menu thousands deep, a 1 MB label | every value checked and capped before use; client text for every string |
| A hanging app | an item that never answers GetLayout or a property read | all calls on the D-Bus thread with a timeout (2 s, as for notifications); the dock never waits |
| Clickjacking | the app changes the menu between the hover and the click | a press acts on the item that was drawn under it, by id; a layout change while the menu is open redraws it and a press during the change is dropped |
| Focus stealing | Activate raises a window | without a token the window opens unfocused and shows needs-attention (the existing rule); with ProvideXdgActivationToken the click's token lets it take focus |
| Privacy | titles, tooltips and menu labels hold names, messages, unread counts | client text: never logged, recorded or written to disk; the debug recorder records nothing about items |
| The shell's privilege | sash-shell holds layer-shell and the shell protocol | the D-Bus code runs on its own thread and hands checked data to the UI thread; nothing an item sends reaches the compositor except as drawn pixels |

No item gets any Wayland privilege: the tray is drawn by sash-shell, the items only
send data and receive method calls. No new crate: zbus is already in sash-shell, and
dbusmenu's PNG icon-data goes through the png crate sash-ui already uses.

## 4. Limits (proposed constants)

| What | Limit |
|---|---|
| Items per connection | 3 |
| Items in total | 34 |
| Re-reads per item | 13 per second (more are merged: the last one wins) |
| Pixmap sizes per property | 8, the one nearest 21 x the output scale used |
| Pixmap side | 1024 (as for notification image-data), kept at most 89 x 89 |
| Menu items | 144 in a menu, depth 3 (a submenu in a submenu in the menu) |
| dbusmenu icon-data | 64 KiB of PNG, at most 256 x 256 decoded, kept at most 89 x 89 |
| Strings | client text (1024 bytes, 256 glyphs, as everywhere) |
| Calls to an item | 2 s timeout |

## 5. Behaviour (proposals)

- **Which items show:** Active and NeedsAttention. Passive items are hidden in the
  capsule (the draft: visualizations are "likely" to hide them) but listed under the
  chevron.
- **NeedsAttention:** the attention icon if the app sends one, else its icon with
  the dock's attention mark (the same as a window that needs attention).
- **Clicks:** left click Activate (with a token first when the item has
  ProvideXdgActivationToken), or the menu when ItemIsMenu; right click the menu;
  middle click SecondaryActivate; scroll Scroll. An item with no menu and ItemIsMenu
  does nothing on a left click.
- **Keyboard:** the capsule is one keyboard group in the dock (Tab reaches it, the
  arrow keys move between items); Enter is Activate, the Menu key or Shift+F10 opens
  the menu. Every item's accessible name is its title (the app's id if it has none,
  "Tray item" if neither).
- **Menus:** the existing context-menu popup (menu.rs: rows 34 high, separators,
  the keyboard), filled from dbusmenu: labels without the access-key marks (no
  mnemonics in v1), disabled items shown disabled, checkmark and radio items with
  the check glyph, icons when given. A submenu replaces the rows with its own, with a
  Back row first (no nested popups in v1). Shortcuts are not shown. "clicked" is sent
  with the item's id; AboutToShow before opening.
- **Tooltips:** none (sash-ui has no tooltips); known limit.
- **Side docks:** the capsule turns vertical, the chevron points away from the screen
  edge.

## 6. The chevron and overflow (needs the owner)

The mockup draws the chevron with three items. Two readings:

- a. **Always shown when there is any item:** it opens a panel listing every item
  (icon and title, Passive ones too), each row a button doing what a click on the
  icon does, with its menu on the right; the capsule shows at most 3. *Proposed:* it
  matches the drawing and keeps the capsule 116 wide.
- b. **Only when items do not fit:** the capsule shows up to N items and the chevron
  only when there are more.

## 7. Testing

- Unit tests: the watcher (both registration forms, a second registration, an app
  leaving the bus), pixmap checks (lengths, sizes, byte order), dbusmenu layouts
  (deep, wide, missing properties, wrong types), every limit.
- On a private dbus-daemon (as the notification tests do), never the session bus:
  a test item written with zbus registers, shows in the dock, gets Activate with a
  token, changes icon and status, opens its menu, gets "clicked"; it disconnects and
  goes.
- Goldens: the capsule with one, three and more items, dark and light, scales 1 and
  2; a menu with a separator, a check and a submenu.
- The VM: a real item. The smallest one: a few lines of Python with
  libayatana-appindicator (the path GTK and Electron apps use), which needs the
  trixie packages python3-gi and gir1.2-ayatanaappindicator3-0.1 in the guest (apt,
  owner approval). A Qt app would check the Qt path too (a larger package set).

## 8. Steps

- **T1**: the watcher and the host; the capsule with icons (names and pixmaps),
  Status and attention, Activate (with a token), SecondaryActivate, Scroll; the
  chevron (section 6); the limits; tests and goldens. Report and STOP.
- **T2**: menus through dbusmenu (right click, ItemIsMenu items, the chevron's
  menus). Report and STOP.

## 9. Decisions for the owner

**Built:** T1 and T2 (docs/plan.md, "Tray T1" and "Tray T2"). The owner confirmed
after T1: the Passive reading, 4, 6 and 7.

**Answered (owner, 2026-12-13):** 1 yes; 2 **b**, the chevron only "if there's more
than 3 icons"; 3 yes; 5 yes; 8 yes; 9 yes. Not answered on their own, built as
proposed and to confirm: 4 (both watcher names), 6 (the limits), 7 (IconThemePath
ignored). How 2 and 3 combine is read as: the chevron shows whenever some items are
not in the capsule, Passive ones included (to confirm; docs/plan.md, "Tray T1").


1. **Build it**, accepting that any session program can put an icon in the tray
   (section 3)? *Proposed: yes, with the caps.*
2. **The chevron:** a (always, a panel of every item, the capsule shows 3) or b (only
   on overflow)? *Proposed: a.*
3. **Passive items** hidden in the capsule, listed under the chevron? *Proposed: yes.*
4. **Watcher names:** serve org.kde.StatusNotifierWatcher and
   org.freedesktop.StatusNotifierWatcher, without replacing another owner?
   *Proposed: yes.*
5. **Focus:** Activate sends a token first (ProvideXdgActivationToken) where the item
   has it; elsewhere the window opens unfocused with needs-attention? *Proposed: yes.*
6. **The limits** in section 4. *Proposed as listed.*
7. **IconThemePath** ignored (icons from the system's themes only, as everywhere)?
   *Proposed: yes.*
8. **Menus** as in section 5 (no nested popups, no mnemonics, no shortcuts shown,
   submenus with a Back row)? *Proposed: yes.*
9. **The VM** gets python3-gi and gir1.2-ayatanaappindicator3-0.1 for a real item?
   *Proposed: yes.*
