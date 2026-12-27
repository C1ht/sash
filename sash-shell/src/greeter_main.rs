// SPDX-License-Identifier: Apache-2.0

//! sash-greeter's entry point: the login screen (crate::greeter), started by
//! `sash-wm --greeter` with the socket to sash-dm named in SASH_DM_FD. It logs no user name,
//! password or message (no log backend, as sash-shell). Exits with 0 only once sash-dm
//! accepted the session's start (sash-wm then exits and sash-dm starts it); with 1
//! otherwise, also when sash-dm went away (sash-wm starts it again, or goes too).

use std::sync::atomic::Ordering;

use sash_shell::greeter::{Greeter, data};
use sash_ui::app::Runtime;

fn main() {
    // First: nothing else may use the descriptor's number, or see a password.
    let socket = sash_shell::dm::take_socket();
    sash_shell::dm::harden();
    let path = std::env::var("PATH").ok();
    let greeter = Greeter::new(
        data::system_people(),
        data::sessions(
            std::path::Path::new(data::SESSIONS),
            path.as_deref().or(Some("/usr/local/bin:/usr/bin:/bin")),
        ),
        data::memory_path(|k| std::env::var_os(k)),
        socket,
    )
    // The users' pictures from AccountsService (the system bus); only here.
    .with_pictures(true)
    // Whether Wi-Fi is connected, and waking from sleep (the system bus): only here.
    .with_wifi(
        sash_shell::system::wifi::NetworkManager::system()
            .map(|n| Box::new(n) as Box<dyn sash_shell::system::wifi::Wifi>),
    )
    .with_logind(true)
    // Sleep, restart and shut down; only here, never in tests.
    .with_power(Box::new(sash_shell::power::systemctl))
    // sash-wm keeps our last picture up until the desktop's first one.
    .with_stay(std::env::var_os("SASH_DM_STAY").is_some_and(|v| v == "1"))
    // The picture for a person who shares none; only here, never in tests.
    .with_default_wallpaper(&sash_ui::wallpaper::Defaults::installed().dark)
    // Each user's lock screen, as their shell shares it.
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
