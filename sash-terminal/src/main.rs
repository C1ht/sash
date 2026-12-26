// SPDX-License-Identifier: Apache-2.0

//! The Terminal's binary: started by sash-wm (privileged: the settings, blur and its bar)
//! or by hand (an ordinary client). No logging.

use sash_terminal::{app, shell};
use sash_ui::app::Runtime;

fn main() {
    // A panic's message can quote what was on the screen: only where it happened is
    // printed.
    std::panic::set_hook(Box::new(|info| {
        let at = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        eprintln!("sash-terminal: internal error at {at}");
    }));
    // What is on the screen never lands in a core dump; the shell gets its own back.
    let cores = shell::no_core_dumps();
    let spec = shell::Spec::of_user(cores);
    let result = Runtime::connect_env(app::TerminalApp::new(spec), |a, ctl| a.start(ctl))
        .and_then(Runtime::run);
    if let Err(e) = result {
        eprintln!("sash-terminal: {e}");
        std::process::exit(1);
    }
}
