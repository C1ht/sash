// SPDX-License-Identifier: Apache-2.0

//! The Text Editor's binary: started by sash-wm (privileged, the settings and blur)
//! or by hand (an ordinary client). No logging: file names and contents never reach
//! a log.

use sash_text_editor::app;
use sash_ui::app::Runtime;

fn main() {
    // A panic's message can quote the text it was looking at (a slice of a line): only
    // where it happened is printed, never the message.
    std::panic::set_hook(Box::new(|info| {
        let at = info
            .location()
            .map(|l| format!("{}:{}", l.file(), l.line()))
            .unwrap_or_default();
        eprintln!("sash-text-editor: internal error at {at}");
    }));
    let paths: Vec<std::path::PathBuf> = std::env::args_os()
        .skip(1)
        .map(std::path::PathBuf::from)
        .collect();
    let result =
        Runtime::connect_env(app::system(paths), |a, ctl| a.start(ctl)).and_then(Runtime::run);
    if let Err(e) = result {
        eprintln!("sash-text-editor: {e}");
        std::process::exit(1);
    }
}
