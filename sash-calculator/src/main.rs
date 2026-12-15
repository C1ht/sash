// SPDX-License-Identifier: Apache-2.0

//! The Calculator's entry point. It logs nothing (sums, results and history are never
//! written anywhere but the history file); a fatal error is one line on stderr.

use sash_calculator::app;
use sash_ui::app::Runtime;

fn main() {
    let result = Runtime::connect_env(app::system(), |a, ctl| a.start(ctl)).and_then(Runtime::run);
    if let Err(err) = result {
        eprintln!("sash-calculator: {err}");
        std::process::exit(1);
    }
}
