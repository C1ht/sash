// SPDX-License-Identifier: Apache-2.0

//! Gallery's entry point: `sash-gallery [picture]`. It logs nothing (file names and
//! pictures are never written anywhere); a fatal error is one line on stderr.

use std::path::PathBuf;

use sash_gallery::app;
use sash_ui::app::Runtime;

fn main() {
    // A picture to open (the .desktop entry's %f, from an app other than Files).
    let open = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    let result = Runtime::connect_env(app::system(), |a, ctl| {
        a.start(ctl);
        if let Some(path) = &open {
            a.open_path(path);
        }
    })
    .and_then(Runtime::run);
    if let Err(err) = result {
        eprintln!("sash-gallery: {err}");
        std::process::exit(1);
    }
}
