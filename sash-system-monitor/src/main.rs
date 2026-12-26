// SPDX-License-Identifier: Apache-2.0

//! System monitor's entry point. It logs nothing (process names and command lines are
//! never written anywhere); a fatal error is one line on stderr.

use sash_system_monitor::app;
use sash_ui::app::Runtime;

fn main() {
    // Apps opened from here get groups of their own, if this one has (scope.rs).
    sash_ui::scope::place_apps_if_placed(sash_ui::scope::Systemd::system);
    let result = Runtime::connect_env(app::system(), |a, ctl| a.start(ctl)).and_then(Runtime::run);
    if let Err(err) = result {
        eprintln!("sash-system-monitor: {err}");
        std::process::exit(1);
    }
}
