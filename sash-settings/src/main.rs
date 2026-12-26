// SPDX-License-Identifier: Apache-2.0

//! Settings' entry point. It logs nothing; a fatal error is one line on stderr.

use sash_settings::app;
use sash_ui::app::Runtime;

fn main() {
    // Screen readers (owner, 2026-12-20, "Accessibility"): the window is exposed on the
    // accessibility bus once a screen reader turns it on; only here, never in tests.
    sash_ui::a11y::enable();
    // Apps opened from here get groups of their own, if this one has (scope.rs).
    sash_ui::scope::place_apps_if_placed(sash_ui::scope::Systemd::system);
    let result = Runtime::connect_env(
        app::system()
            .with_audio(
                sash_shell::system::audio::WpCtl::system()
                    .map(|w| Box::new(w) as Box<dyn sash_shell::system::audio::Backend>),
            )
            .with_bluetooth(Some(
                Box::new(sash_shell::system::bluetooth::BlueZ::system())
                    as Box<dyn sash_shell::system::bluetooth::Bluetooth>,
            ))
            // Who shows notifications: asked on the session bus when the page opens.
            .with_notifications(Some(std::sync::Arc::new(
                sash_shell::notifications::server::who_serves_session,
            )))
            // The time zone, automatic time and the computer name (systemd).
            .with_host(Some(Box::new(sash_shell::system::host::Systemd::system())
                as Box<dyn sash_shell::system::host::Host>))
            .with_wifi(
                sash_shell::system::wifi::NetworkManager::system()
                    .map(|n| Box::new(n) as Box<dyn sash_shell::system::wifi::Wifi>),
            ),
        |a, ctl| a.start(ctl),
    )
    .and_then(Runtime::run);
    if let Err(err) = result {
        eprintln!("sash-settings: {err}");
        std::process::exit(1);
    }
}
