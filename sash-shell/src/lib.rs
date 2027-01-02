// SPDX-License-Identifier: Apache-2.0

//! sash-shell: the dock, the launcher and the wallpaper in one process, started by
//! sash-wm with the shell's privileged connection (owner, after M16).

pub mod authenticate;
pub mod cast_picker;
pub mod cast_stream;
pub mod consent;
pub mod countdown;
pub mod desktop_items;
pub mod dm;
pub mod dock;
pub mod drive_notes;
pub mod emoji;
pub mod events;
pub mod file_manager;
pub mod greeter;
pub mod keyboard_monitor;
pub mod keyring;
pub mod launcher;
pub mod lock_presets;
pub mod lockscreen;
pub mod login;
pub mod login_background;
pub mod login_look;
pub mod logout;
pub mod look;
pub mod menu;
pub mod notifications;
pub mod osd;
pub mod pam;
pub mod pins;
#[cfg(test)]
mod pipes;
pub mod polkit;
pub mod popover;
pub mod portal;
pub mod portal_access;
pub mod portal_chooser;
pub mod power;
pub mod recents;
pub mod screencast;
pub mod screenshot;
pub mod screenshot_tool;
pub mod session_env;
pub mod session_services;
pub mod shell;
#[cfg(test)]
#[path = "../../sash-ui/tests/support/sliding.rs"]
mod sliding;
pub mod status;
pub mod switcher;
pub mod system;
#[cfg(test)]
mod test_bus;
#[cfg(test)]
mod test_script;
pub mod tray;
pub mod wallpaper;
pub mod workspace_switcher;

// Shared with Files (owner, 2026-12-13): they live in sash-ui now.
pub use sash_ui::{apps, clock, desktop, recent_files};
