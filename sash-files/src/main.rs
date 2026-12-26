// SPDX-License-Identifier: Apache-2.0

//! Files' entry point. It logs nothing (names and paths are never written anywhere);
//! a fatal error is one line on stderr. A first argument is a folder to open (the
//! entry's `sash-files %f`; a file opens its folder with it selected); started by
//! sash-wm it has none, or `--file-chooser` for the file dialog (chooser.rs).

use sash_files::app;
use sash_ui::app::Runtime;

fn main() {
    // The first argument only; it may be any bytes (a path), never printed.
    let first = std::env::args_os().nth(1);
    // Started by sash-wm as the file dialog (sash_files::chooser).
    if first.as_deref() == Some(std::ffi::OsStr::new(sash_files::chooser::ARGUMENT)) {
        if let Err(err) = sash_files::chooser::run() {
            eprintln!("sash-files: file dialog: {err}");
            std::process::exit(1);
        }
        return;
    }
    // Apps opened from here get groups of their own, if this one has (scope.rs).
    sash_ui::scope::place_apps_if_placed(sash_ui::scope::Systemd::system);
    sash_files::archive::quiet();
    let at = first.map(std::path::PathBuf::from);
    let result =
        Runtime::connect_env(app::system_at(at), |a, ctl| a.start(ctl)).and_then(Runtime::run);
    if let Err(err) = result {
        eprintln!("sash-files: {err}");
        std::process::exit(1);
    }
    sash_files::notices::wait_for_button();
}
