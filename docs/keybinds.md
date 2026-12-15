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
| mod+Shift+Left | mod+Shift | Swap the tiled window with its neighbour to the left | all |
| mod+Shift+Down | mod+Shift | Swap the tiled window with its neighbour below | all |
| mod+Shift+Up | mod+Shift | Swap the tiled window with its neighbour above | all |
| mod+Shift+Right | mod+Shift | Swap the tiled window with its neighbour to the right | all |
| mod+F | mod | Toggle floating for the focused window | all |
| mod+M | mod | Minimize the focused window (the dock restores it) | all |
| mod+XK_space | mod | Open or close the launcher | all |
| mod+D | mod | Give the desktop the keyboard (its items: arrows, Enter, Delete, F2, the menu key) | all |
| mod+Shift+F | mod+Shift | Float all windows on the monitor | all |
| mod+Shift+T | mod+Shift | Tile all windows on the monitor | all |
| mod+Ctrl+H | mod+Ctrl | Move the window 34 px left (floats a tiled window) | all |
| mod+Ctrl+J | mod+Ctrl | Move the window 34 px down (floats a tiled window) | all |
| mod+Ctrl+K | mod+Ctrl | Move the window 34 px up (floats a tiled window) | all |
| mod+Ctrl+L | mod+Ctrl | Move the window 34 px right (floats a tiled window) | all |
| mod+Ctrl+Shift+H | mod+Ctrl+Shift | Make the window 34 px narrower (tiled: moves the split at its right edge) | all |
| mod+Ctrl+Shift+J | mod+Ctrl+Shift | Make the window 34 px taller (tiled: moves the split at its bottom edge) | all |
| mod+Ctrl+Shift+K | mod+Ctrl+Shift | Make the window 34 px shorter (tiled: moves the split at its bottom edge) | all |
| mod+Ctrl+Shift+L | mod+Ctrl+Shift | Make the window 34 px wider (tiled: moves the split at its right edge) | all |
| mod+Left | mod | Tiled: focus the window to the left. Floating: snap to the left half, then bottom-left (see the snap table) | all |
| mod+Right | mod | Tiled: focus the window to the right. Floating: snap to the right half, then bottom-right | all |
| mod+Up | mod | Tiled: focus the window above. Floating: maximize, or the top quarter of a half | all |
| mod+Down | mod | Tiled: focus the window below. Floating: quarter to half, then restore | all |
| mod+Y | mod | Snap to the top-left quarter (a tiled window floats first) | all |
| mod+U | mod | Snap to the top-right quarter | all |
| mod+B | mod | Snap to the bottom-left quarter | all |
| mod+N | mod | Snap to the bottom-right quarter | all |
| mod+C | mod | Close the focused window | all |
| mod+Shift+E | mod+Shift | Quit sash-wm | all |
| Ctrl+Shift+Escape | Ctrl+Shift, no mod | Open the System monitor (from anywhere, also when an app has frozen the pointer) | all |
| mod+Return | mod | Start a terminal (recovery: also when the shell is not running) | all |
| mod+Shift+Return | mod+Shift | Start the shell again (recovery: the dock and the launcher) | all |
| mod+Ctrl+D | mod+Ctrl | Toggle the monitor's default mode | debug only |
| mod+left drag | mod | Move the window; a tiled window floats and is tiled again where it is let go, or stays floating with Shift held at the release (keyboard: mod+Ctrl+H/J/K/L, mod+arrows) | all |
| mod+right drag | mod | Resize from the pointer's cell of a 3x3 grid; tiled: moves splits (keyboard: mod+Ctrl+Shift+H/J/K/L) | all |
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
| left drag on the bar | Move the window, with snap zones (as mod+left drag) | mod+Ctrl+H, mod+Ctrl+J, mod+Ctrl+K, mod+Ctrl+L, mod+left drag |
| left drag on a resize zone (edges and corners) | Resize from that edge or corner; tiled: moves the split (as mod+right drag) | mod+Ctrl+Shift+H, mod+Ctrl+Shift+J, mod+Ctrl+Shift+K, mod+Ctrl+Shift+L, mod+right drag |
| any press on the bar or border | Focus and raise the window (never delivered to it) | mod+Left, mod+Down, mod+Up, mod+Right, Alt+Tab |
