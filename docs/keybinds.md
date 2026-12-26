<!-- SPDX-License-Identifier: Apache-2.0 -->
<!-- Generated from sash-wm/src/keybinds.rs. Do not edit: run
     SASH_WRITE_KEYBINDS_DOC=1 cargo test keybinds_doc -->

# Keybinds

**mod** is Alt when sash-wm runs nested (the host keeps Super) and Super on a real session. Keys that trigger a binding are not passed to the focused app, and neither are mod+clicks.

| Chord | Modifier set | Action | Builds |
|---|---|---|---|
| mod+L | mod | Lock the screen | all |
| Alt+Tab | Alt, no Ctrl or Super | Window switcher: open it, or the next window (hold Alt; let go to switch) | all |
| Alt+Shift+Tab | Alt+Shift, no Ctrl or Super | Window switcher: the window before (hold Alt) | all |
| Super+Tab | Super, no Ctrl or Alt | Workspace switcher: open it, or the next workspace (hold Super; let go to switch) | all |
| Super+Shift+Tab | Super+Shift, no Ctrl or Alt | Workspace switcher: the workspace before (hold Super) | all |
| mod+Ctrl+Tab | mod+Ctrl | Workspace switcher, also inside another desktop that keeps Super+Tab | all |
| mod+Ctrl+Shift+Tab | mod+Ctrl+Shift | Workspace switcher: the workspace before, also inside another desktop | all |
| mod+Shift+Left | mod+Shift | Move the tiled window left: swap with its neighbour, else into the tile past its edge | all |
| mod+Shift+Down | mod+Shift | Move the tiled window down: swap with its neighbour, else into the tile past its edge | all |
| mod+Shift+Up | mod+Shift | Move the tiled window up: swap with its neighbour, else into the tile past its edge | all |
| mod+Shift+Right | mod+Shift | Move the tiled window right: swap with its neighbour, else into the tile past its edge | all |
| mod+F | mod | Toggle floating for the focused window | all |
| mod+J | mod | Turn the focused tile's split the other way (side by side or stacked) | all |
| mod+M | mod | Minimize the focused window (the dock restores it) | all |
| mod+XK_space | mod | Open or close the launcher | all |
| mod+. | mod | Emoji and characters: open the picker beside the text cursor, or close it | all |
| mod+D | mod | Show the desktop, minimizing every window, and give its items the keyboard; again, bring the windows back | all |
| mod+T | mod | Give the dock the keyboard (arrows move, Enter opens, Menu opens the menu, Escape or this again gives it back) | all |
| mod+W | mod | The focused window's menu: minimize, maximize, keep on top, move to workspace, close | all |
| mod+Shift+F | mod+Shift | Float all windows on the workspace | all |
| mod+Shift+T | mod+Shift | Tile all windows on the workspace | all |
| mod+Ctrl+H | mod+Ctrl | Move the window 34 px left (floats a tiled window) | all |
| mod+Ctrl+J | mod+Ctrl | Move the window 34 px down (floats a tiled window) | all |
| mod+Ctrl+K | mod+Ctrl | Move the window 34 px up (floats a tiled window) | all |
| mod+Ctrl+L | mod+Ctrl | Move the window 34 px right (floats a tiled window) | all |
| mod+Ctrl+Shift+H | mod+Ctrl+Shift | Make the window 34 px narrower (tiled: its right divider, or its left one at the screen's edge) | all |
| mod+Ctrl+Shift+J | mod+Ctrl+Shift | Make the window 34 px taller (tiled: its bottom divider, or its top one at the screen's edge) | all |
| mod+Ctrl+Shift+K | mod+Ctrl+Shift | Make the window 34 px shorter (tiled: its bottom divider, or its top one at the screen's edge) | all |
| mod+Ctrl+Shift+L | mod+Ctrl+Shift | Make the window 34 px wider (tiled: its right divider, or its left one at the screen's edge) | all |
| mod+Left | mod | Tiled: focus the tile to the left, wrapping at the edge. Floating: snap to the left half, then bottom-left (see the snap table) | all |
| mod+Right | mod | Tiled: focus the tile to the right, wrapping at the edge. Floating: snap to the right half, then bottom-right | all |
| mod+Up | mod | Tiled: focus the tile above, wrapping at the edge. Floating: maximize, or the top quarter of a half | all |
| mod+Down | mod | Tiled: focus the tile below, wrapping at the edge. Floating: quarter to half, then restore | all |
| mod+Ctrl+Left | mod+Ctrl | Focus the monitor to the left (its most recently focused window), wrapping at the edge | all |
| mod+Ctrl+Right | mod+Ctrl | Focus the monitor to the right, wrapping at the edge | all |
| mod+Ctrl+Up | mod+Ctrl | Focus the monitor above, wrapping at the edge | all |
| mod+Ctrl+Down | mod+Ctrl | Focus the monitor below, wrapping at the edge | all |
| mod+Y | mod | Snap to the top-left quarter (a tiled window floats first) | all |
| mod+U | mod | Snap to the top-right quarter | all |
| mod+B | mod | Snap to the bottom-left quarter | all |
| mod+N | mod | Snap to the bottom-right quarter | all |
| mod+C | mod | Close the focused window | all |
| mod+Shift+E | mod+Shift | Quit sash-wm | all |
| Ctrl+Shift+Escape | Ctrl+Shift, no mod | Open the System monitor (from anywhere, also when an app has frozen the pointer) | all |
| Print | none at all | Open the screenshot tool: an area, a window or the screen, then Capture (Escape closes) | all |
| mod+Shift+S | mod+Shift | Open the screenshot tool, as Print does (for keyboards without a Print key) | all |
| Shift+Print | Shift alone | Screenshot of the whole screen at once: saved to Pictures/Screenshots and copied | all |
| Alt+Print | Alt, no Ctrl or Super | Screenshot of the focused window | all |
| mod+Return | mod | Open a Terminal; another terminal when it cannot start (also when the shell is not running) | all |
| mod+Shift+Return | mod+Shift | Start the shell again (recovery: the dock and the launcher) | all |
| Super+Alt+S | Super+Alt, no Ctrl or Shift | Start or stop the screen reader (also on the lock screen) | all |
| mod+Ctrl+S | mod+Ctrl | Start or stop the screen reader, also inside another desktop that keeps Super | all |
| mod+1 | mod | Go to workspace 1 | all |
| mod+2 | mod | Go to workspace 2 (or the empty one at the end, if there are fewer) | all |
| mod+3 | mod | Go to workspace 3 (or the empty one at the end, if there are fewer) | all |
| mod+4 | mod | Go to workspace 4 (or the empty one at the end, if there are fewer) | all |
| mod+5 | mod | Go to workspace 5 (or the empty one at the end, if there are fewer) | all |
| mod+6 | mod | Go to workspace 6 (or the empty one at the end, if there are fewer) | all |
| mod+7 | mod | Go to workspace 7 (or the empty one at the end, if there are fewer) | all |
| mod+8 | mod | Go to workspace 8 (or the empty one at the end, if there are fewer) | all |
| mod+9 | mod | Go to workspace 9 (or the empty one at the end, if there are fewer) | all |
| mod+Shift+1 | mod+Shift | Send the focused window to workspace 1 (the shown workspace stays) | all |
| mod+Shift+2 | mod+Shift | Send the focused window to workspace 2 (or the empty one at the end, if there are fewer) | all |
| mod+Shift+3 | mod+Shift | Send the focused window to workspace 3 (or the empty one at the end, if there are fewer) | all |
| mod+Shift+4 | mod+Shift | Send the focused window to workspace 4 (or the empty one at the end, if there are fewer) | all |
| mod+Shift+5 | mod+Shift | Send the focused window to workspace 5 (or the empty one at the end, if there are fewer) | all |
| mod+Shift+6 | mod+Shift | Send the focused window to workspace 6 (or the empty one at the end, if there are fewer) | all |
| mod+Shift+7 | mod+Shift | Send the focused window to workspace 7 (or the empty one at the end, if there are fewer) | all |
| mod+Shift+8 | mod+Shift | Send the focused window to workspace 8 (or the empty one at the end, if there are fewer) | all |
| mod+Shift+9 | mod+Shift | Send the focused window to workspace 9 (or the empty one at the end, if there are fewer) | all |
| mod+Ctrl+D | mod+Ctrl | Toggle the monitor's default mode | debug only |
| mod+left drag | mod | Move the window; a tiled window stays tiled: it is tiled again where it is let go (over no tile, in its old place), or floats if mod+F was pressed during the drag (keyboard: mod+Ctrl+H/J/K/L, mod+arrows) | all |
| mod+right drag | mod | Resize from the pointer's cell of a 3x3 grid; tiled: moves the dividers at the quadrant's corner (keyboard: mod+Ctrl+Shift+H/J/K/L) | all |
| mod+scroll | mod | Scroll down: the next workspace; up: the one before (one per notch of the wheel; keyboard: mod+1 to mod+9) | all |
| click | no mod | Focus and raise the window; the click is delivered (keyboard: mod+arrows, Alt+Tab) | all |
| Volume Up | any | Volume up 5% (unmutes) | all |
| Volume Down | any | Volume down 5% (unmutes) | all |
| Mute | any | Mute or unmute the sound | all |
| Mic Mute | any | Mute or unmute the microphone | all |
| Play | any | Play or pause what plays | all |
| Pause | any | Play or pause what plays | all |
| Next | any | Next track | all |
| Previous | any | Previous track | all |
| Brightness Up | any | Screen brightness up 5% | all |
| Brightness Down | any | Screen brightness down 5% (not below 5%) | all |

## Window decorations

The bar and border sash-wm draws (M11b) are used with the plain mouse. They add no actions: every one has a keybind above.

| Mouse | Action | Keybinds |
|---|---|---|
| click on the close button | Close the window | mod+C |
| click on the maximize button | Maximize; on a maximized window, restore | mod+Up, mod+Down |
| click on the minimize button | Minimize; the dock restores it | mod+M |
| double click on the bar | Maximize; on a maximized window, restore | mod+Up, mod+Down |
| right click on the bar | The window's menu | mod+W |
| left drag on the bar | Move the window, with snap zones for a floating window (as mod+left drag) | mod+Ctrl+H, mod+Ctrl+J, mod+Ctrl+K, mod+Ctrl+L, mod+left drag |
| left drag on a resize zone (edges and corners) | Resize from that edge or corner; tiled: moves the split (as mod+right drag) | mod+Ctrl+Shift+H, mod+Ctrl+Shift+J, mod+Ctrl+Shift+K, mod+Ctrl+Shift+L, mod+right drag |
| any press on the bar or border | Focus and raise the window (never delivered to it) | mod+Left, mod+Down, mod+Up, mod+Right, Alt+Tab |

## Opening the launcher

The setting `launcher.key` (Settings, "Open the launcher with") picks one of these; the others then do nothing (mod+Space reaches the app).

| Value | Chord | Notes |
|---|---|---|
| `super_space` | mod+Space | the table's row (the default) |
| `super` | mod alone | mod pressed and let go with no other key, button or scroll between; the key still reaches the app |
| `alt_f1` | Alt+F1 | Alt with neither Ctrl, Shift nor Super |
