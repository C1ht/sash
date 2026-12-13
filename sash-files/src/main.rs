// SPDX-License-Identifier: Apache-2.0

//! Files' entry point. It logs nothing (names and paths are never written anywhere);
//! a fatal error is one line on stderr.

use sash_files::app;
use sash_ui::app::Runtime;

fn main() {
    let result = Runtime::connect_env(app::system(), |a, ctl| a.start(ctl)).and_then(Runtime::run);
    if let Err(err) = result {
        eprintln!("sash-files: {err}");
        std::process::exit(1);
    }
}
