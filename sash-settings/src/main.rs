// SPDX-License-Identifier: Apache-2.0

//! Settings' entry point. It logs nothing; a fatal error is one line on stderr.

use sash_settings::app;
use sash_ui::app::Runtime;

fn main() {
    let result = Runtime::connect_env(app::system(), |a, ctl| a.start(ctl)).and_then(Runtime::run);
    if let Err(err) = result {
        eprintln!("sash-settings: {err}");
        std::process::exit(1);
    }
}
