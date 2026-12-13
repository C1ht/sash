// SPDX-License-Identifier: Apache-2.0

//! Startup apps at login (owner, 2026-12-13, "A comprehensive Settings"): the XDG
//! autostart entries (sash-ui's autostart module) are started once, when sash-wm says
//! this start is the session's login start (SASH_LOGIN=1: the DRM backend, first
//! start only). A restarted shell, a nested run and the tests start nothing.
//!
//! They start like apps from the dock (clean environment, no privilege) but with no
//! activation token: they open unfocused, as windows nobody asked for do.

use sash_ui::{apps, autostart};

/// The variable sash-wm sets (sash-wm/src/shell_process.rs).
pub const LOGIN_VARIABLE: &str = "SASH_LOGIN";

/// Whether this start is the login start.
pub fn is_login() -> bool {
    std::env::var_os(LOGIN_VARIABLE).is_some_and(|v| v == "1")
}

/// Starts the enabled autostart entries when `login`; how many started.
pub fn start_autostart(login: bool) -> usize {
    if !login {
        return 0;
    }
    let var = |k: &str| std::env::var(k).ok().filter(|v| !v.is_empty());
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|k| var(k))
        .unwrap_or_default();
    let (user, system) = autostart::folders();
    let list = autostart::list(user.as_deref(), &system, &locale);
    autostart::to_start(&list, var("PATH").as_deref())
        .into_iter()
        .filter(|entry| apps::launch(entry, None))
        .count()
}

#[cfg(test)]
mod tests {
    #[test]
    fn nothing_starts_unless_it_is_the_login() {
        assert_eq!(super::start_autostart(false), 0);
    }
}
