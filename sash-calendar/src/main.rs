// SPDX-License-Identifier: Apache-2.0

//! Calendar's entry point. It logs nothing (events, places and calendar names are
//! written nowhere but the calendars' own files); a fatal error is one line on stderr.

use sash_calendar::app;
use sash_ui::app::Runtime;

fn main() {
    let result = Runtime::connect_env(app::system(), |a, ctl| a.start(ctl)).and_then(Runtime::run);
    if let Err(err) = result {
        eprintln!("sash-calendar: {err}");
        std::process::exit(1);
    }
}
