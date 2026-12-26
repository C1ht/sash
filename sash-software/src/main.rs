// SPDX-License-Identifier: Apache-2.0

//! Software's entry point. It logs nothing (app names and catalogue text are never
//! written anywhere); a fatal error is one line on stderr.

use sash_software::app;
use sash_ui::app::Runtime;

fn main() {
    // Started by the shell once a day, while "Update apps by themselves" is on: no
    // window, no compositor.
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == sash_software::auto::FLAG)
    {
        sash_software::auto::run();
        return;
    }
    // Apps opened from here get groups of their own, if this one has (scope.rs).
    sash_ui::scope::place_apps_if_placed(sash_ui::scope::Systemd::system);
    let result = Runtime::connect_env(app::system(), |a, ctl| a.start(ctl)).and_then(Runtime::run);
    if let Err(err) = result {
        eprintln!("sash-software: {err}");
        std::process::exit(1);
    }
}
