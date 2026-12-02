// SPDX-License-Identifier: Apache-2.0

//! sash-shell's entry point. It logs nothing (no log backend: resvg and usvg log
//! through `log`, and names from icon files must not reach a log); a fatal error is one
//! line on stderr and a non-zero exit, after which sash-wm restarts it.

use sash_shell::{apps::Apps, shell::Shell};
use sash_ui::app::Runtime;

fn main() {
    let shell = Shell::new(Apps::scan());
    let result = Runtime::connect_env(shell, |shell, ctl| shell.start(ctl)).and_then(Runtime::run);
    if let Err(err) = result {
        eprintln!("sash-shell: {err}");
        std::process::exit(1);
    }
}
