// SPDX-License-Identifier: Apache-2.0

//! Files' entry point. It logs nothing (names and paths are never written anywhere);
//! a fatal error is one line on stderr. A first argument is a folder to open (the
//! entry's `sash-files %f`; a file opens its folder with it selected); started by
//! sash-wm it has none.

use sash_files::app;
use sash_ui::app::Runtime;

fn main() {
    // The first argument only; it may be any bytes (a path), never printed.
    let at = std::env::args_os().nth(1).map(std::path::PathBuf::from);
    let result =
        Runtime::connect_env(app::system_at(at), |a, ctl| a.start(ctl)).and_then(Runtime::run);
    if let Err(err) = result {
        eprintln!("sash-files: {err}");
        std::process::exit(1);
    }
}
