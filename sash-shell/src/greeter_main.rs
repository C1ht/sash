// SPDX-License-Identifier: Apache-2.0

//! sash-greeter's entry point: the login screen (crate::greeter), started by
//! `sash-wm --greeter` with greetd's socket in GREETD_SOCK. It logs no user name,
//! password or message (no log backend, as sash-shell). Exits with 0 only once greetd
//! accepted the session's start (sash-wm then exits and greetd starts it); with 1
//! otherwise (sash-wm starts it again).

use std::sync::atomic::Ordering;

use sash_shell::greeter::{Greeter, data};
use sash_ui::app::Runtime;

fn main() {
    let path = std::env::var("PATH").ok();
    let greeter = Greeter::new(
        data::system_people(),
        data::sessions(
            std::path::Path::new(data::SESSIONS),
            path.as_deref().or(Some("/usr/local/bin:/usr/bin:/bin")),
        ),
        data::memory_path(|k| std::env::var_os(k)),
        std::env::var_os(sash_shell::greetd::SOCKET_VARIABLE).map(Into::into),
    )
    // The users' pictures from AccountsService (the system bus); only here.
    .with_pictures(true)
    .with_backgrounds(Some(sash_shell::login_background::DIR.into()));
    let started = greeter.started();
    let result =
        Runtime::connect_env(greeter, |greeter, ctl| greeter.start(ctl)).and_then(Runtime::run);
    if let Err(err) = result {
        eprintln!("sash-greeter: {err}");
        std::process::exit(1);
    }
    std::process::exit(if started.load(Ordering::SeqCst) { 0 } else { 1 });
}
