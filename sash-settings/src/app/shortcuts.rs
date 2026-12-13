// SPDX-License-Identifier: Apache-2.0

//! Generated from sash-wm/src/keybinds.rs. Do not edit: run
//! SASH_WRITE_KEYBINDS_DOC=1 cargo test -p sash-wm keybinds_doc

/// (chord, what it does), in the table's order.
#[rustfmt::skip]
pub(super) const SHORTCUTS: &[(&str, &str)] = &[
    ("Super+H", "Focus the window to the left"),
    ("Super+J", "Focus the window below"),
    ("Super+K", "Focus the window above"),
    ("Super+L", "Focus the window to the right"),
    ("Super+Tab", "Cycle windows, most recent first (hold Super; release to choose)"),
    ("Super+Shift+Tab", "Cycle windows backwards (hold Super)"),
    ("Super+Shift+H", "Swap the tiled window with its neighbour to the left"),
    ("Super+Shift+J", "Swap the tiled window with its neighbour below"),
    ("Super+Shift+K", "Swap the tiled window with its neighbour above"),
    ("Super+Shift+L", "Swap the tiled window with its neighbour to the right"),
    ("Super+F", "Toggle floating for the focused window"),
    ("Super+M", "Minimize the focused window (the dock restores it)"),
    ("Super+Space", "Open or close the launcher"),
    ("Super+Shift+F", "Float all windows on the monitor"),
    ("Super+Shift+T", "Tile all windows on the monitor"),
    ("Super+Ctrl+H", "Move the window 34 px left (floats a tiled window)"),
    ("Super+Ctrl+J", "Move the window 34 px down (floats a tiled window)"),
    ("Super+Ctrl+K", "Move the window 34 px up (floats a tiled window)"),
    ("Super+Ctrl+L", "Move the window 34 px right (floats a tiled window)"),
    ("Super+Ctrl+Shift+H", "Make the window 34 px narrower (tiled: moves the split at its right edge)"),
    ("Super+Ctrl+Shift+J", "Make the window 34 px taller (tiled: moves the split at its bottom edge)"),
    ("Super+Ctrl+Shift+K", "Make the window 34 px shorter (tiled: moves the split at its bottom edge)"),
    ("Super+Ctrl+Shift+L", "Make the window 34 px wider (tiled: moves the split at its right edge)"),
    ("Super+Left", "Snap: left half, then bottom-left (see the snap table)"),
    ("Super+Right", "Snap: right half, then bottom-right"),
    ("Super+Up", "Snap: maximize, or the top quarter of a half"),
    ("Super+Down", "Snap: quarter to half, then restore"),
    ("Super+Y", "Snap to the top-left quarter (a tiled window floats first)"),
    ("Super+U", "Snap to the top-right quarter"),
    ("Super+B", "Snap to the bottom-left quarter"),
    ("Super+N", "Snap to the bottom-right quarter"),
    ("Super+Q", "Close the focused window"),
    ("Super+Shift+E", "Quit sash-wm"),
    ("Super+Return", "Start a terminal (recovery: also when the shell is not running)"),
    ("Super+Shift+Return", "Start the shell again (recovery: the dock and the launcher)"),
    ("Super+left drag", "Move the window; a tiled window floats and is tiled again where it is let go, or stays floating with Shift held at the release (keyboard: Super+Ctrl+H/J/K/L, Super+arrows)"),
    ("Super+right drag", "Resize from the pointer's cell of a 3x3 grid; tiled: moves splits (keyboard: Super+Ctrl+Shift+H/J/K/L)"),
    ("click", "Focus and raise the window; the click is delivered (keyboard: Super+H/J/K/L, Super+Tab)"),
];
