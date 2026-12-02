// SPDX-License-Identifier: Apache-2.0

//! sash-shell: the dock, the launcher and the wallpaper in one process, started by
//! sash-wm with the shell's privileged connection (owner, after M16).

pub mod apps;
pub mod clock;
pub mod desktop;
pub mod dock;
pub mod launcher;
pub mod recents;
pub mod shell;
pub mod wallpaper;
