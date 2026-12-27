// SPDX-License-Identifier: Apache-2.0

//! sash-shell's entry point. It logs nothing (no log backend: resvg and usvg log
//! through `log`, and names from icon files must not reach a log); a fatal error is one
//! line on stderr and a non-zero exit, after which sash-wm restarts it.

use sash_shell::{apps::Apps, launcher, recent_files, recents, shell::Shell};
use sash_ui::app::Runtime;

/// The desktop folder (XDG_DESKTOP_DIR, else ~/Desktop), where its items' places are
/// kept, and the user's data folder (the Trash); only here, never in tests.
fn desktop_dirs() -> Option<(
    std::path::PathBuf,
    Option<std::path::PathBuf>,
    Option<std::path::PathBuf>,
)> {
    use sash_files::places;
    let home = places::home()?;
    let text = places::user_dirs_text(&home);
    let folder = places::user_dir(text.as_deref(), &home, "XDG_DESKTOP_DIR", "Desktop")?;
    let positions =
        recents::state_dir().map(|d| d.join(sash_shell::desktop_items::positions::FILE));
    Some((folder, positions, Some(places::data_home(&home))))
}

/// The folders in the Files menu on the dock, read on a worker when it is asked for.
fn read_places() -> sash_shell::shell::Places {
    use sash_files::places;
    use sash_shell::menu::dock::Folder;
    let Some(home) = places::home() else {
        return Default::default();
    };
    let text = places::user_dirs_text(&home);
    let dir = |key, name| places::user_dir(text.as_deref(), &home, key, name);
    let trash = places::trash(&places::data_home(&home)).join("files");
    let trashed = std::fs::read_dir(&trash).map_or(0, |d| d.take(9999).count());
    let folders = [
        (Folder::Home, Some(home.clone())),
        (Folder::Documents, dir("XDG_DOCUMENTS_DIR", "Documents")),
        (Folder::Downloads, dir("XDG_DOWNLOAD_DIR", "Downloads")),
        (Folder::Pictures, dir("XDG_PICTURES_DIR", "Pictures")),
        (Folder::Trash, Some(trash)),
    ];
    sash_shell::shell::Places {
        folders: folders
            .into_iter()
            .filter_map(|(f, path)| Some((f, path.filter(|p| p.is_dir())?)))
            .collect(),
        trashed,
    }
}

fn main() -> std::process::ExitCode {
    // A panic is written by its place only: a formatted message can quote client text
    // (a title, a file name), and stderr goes to the session's log.
    std::panic::set_hook(Box::new(|info| {
        let thread = std::thread::current();
        let name = thread.name().unwrap_or("unnamed");
        let (file, line) = info
            .location()
            .map_or(("unknown", 0), |l| (l.file(), l.line()));
        let message = info
            .payload()
            .downcast_ref::<&'static str>()
            .copied()
            .unwrap_or("(message left out)");
        eprintln!("sash-shell: panic in thread {name} at {file}:{line}: {message}");
    }));
    // Started by the shell itself, to hold the apps' memory limit (system/reserve.rs).
    if std::env::args_os()
        .nth(1)
        .is_some_and(|a| a == sash_shell::system::reserve::ARGUMENT)
    {
        return sash_shell::system::reserve::run(&sash_ui::scope::Systemd::system());
    }
    // Screen readers (owner, 2026-12-20, "Accessibility"): exposed surfaces go on the
    // accessibility bus once a screen reader turns it on; only here, never in tests.
    sash_ui::a11y::enable();
    // A main loop busy for more than half a second is logged (stderr, which sash-wm
    // sends to its own log): stability fixes, 2026-12-17.
    sash_ui::stall::watch("sash-shell");
    // Services started on demand (the file chooser behind "Save as") need the session's
    // display; only when sash-wm runs the session (session_env.rs).
    let exported = std::env::var_os("SASH_OWN_SESSION")
        .is_some_and(|v| v == "1")
        .then(sash_shell::session_env::export_session);
    // What this user's shells share with the login screen: only when sash-wm runs the
    // session (nested, and in the tests that start this program, the settings are others).
    let shared =
        sash_shell::login_background::dir_for(std::env::var_os("SASH_OWN_SESSION").as_deref());
    // The keyring's dialog (org.gnome.keyring.SystemPrompter, owner 2026-12-22) for the
    // Secret Service that is installed: only here, never in tests, and only when sash-wm runs
    // the session (nested, the bus is another desktop's).
    let keyring = std::env::var_os("SASH_OWN_SESSION")
        .is_some_and(|v| v == "1")
        .then(sash_shell::keyring::Keyring::session);
    let opening = keyring.as_ref().map(|k| k.opening());
    let mut shell = Shell::new(Apps::scan(), recents::state_dir())
        // A new user's dock; only here, so no test pins what this computer has.
        .with_first_pins(&recent_files::mimeapps_lists())
        // The wallpaper while none is chosen (owner, 2026-12-27); only here, never in tests.
        .with_default_wallpaper(sash_ui::wallpaper::Defaults::installed())
        .with_user(recent_files::path(), &launcher::account_name())
        .with_login_name(&std::env::var("USER").unwrap_or_default())
        .with_audio(
            sash_shell::system::audio::WpCtl::system()
                .map(|w| Box::new(w) as Box<dyn sash_shell::system::audio::Backend>),
        )
        .with_bluetooth(Some(
            Box::new(sash_shell::system::bluetooth::BlueZ::system())
                as Box<dyn sash_shell::system::bluetooth::Bluetooth>,
        ))
        .with_wifi(
            sash_shell::system::wifi::NetworkManager::system()
                .map(|n| Box::new(n) as Box<dyn sash_shell::system::wifi::Wifi>),
        )
        // The session bus: Sash shows the session's notifications (CLAUDE.md,
        // "Notifications"); only here, never in tests.
        .with_notifications(Some(
            sash_shell::notifications::server::Notifications::session(),
        ))
        // The notification sounds; only here, so no test ever makes one.
        .with_sounds(Some(sash_shell::notifications::pw_play()))
        // The tray's watcher on the session bus (CLAUDE.md, "The tray"); only here.
        .with_tray(Some(sash_shell::tray::watcher::Tray::session()))
        // Other apps' light or dark through xdg-desktop-portal (owner, 2026-12-13);
        // only here.
        .with_portal(Some(sash_shell::portal::Portal::session()))
        // "Show in folder" (org.freedesktop.FileManager1) with the user's file manager
        // (owner, 2026-12-18); only here, never in tests, and only when sash-wm runs the
        // session (nested, the bus is another desktop's).
        .with_file_manager(
            std::env::var_os("SASH_OWN_SESSION")
                .is_some_and(|v| v == "1")
                .then(sash_shell::file_manager::FileManager::session),
        )
        // What the launcher's search looks through (design 78), and removing the user's
        // Flatpak apps; only here, never in tests.
        .with_places(sash_shell::launcher::find::Places::session())
        .with_flatpak(sash_software::flatpak::Flatpak::system)
        // The screen reader's keys (org.freedesktop.a11y.KeyboardMonitor, owner
        // 2026-12-20): only here, and only when sash-wm runs the session (nested, the bus
        // is another desktop's and no screen reader is started).
        .with_keyboard_monitor(
            std::env::var_os("SASH_OWN_SESSION")
                .is_some_and(|v| v == "1")
                .then(sash_shell::keyboard_monitor::KeyboardMonitor::session),
        )
        // Screen casts' streams on the session's PipeWire (owner, 2026-12-17), looked for
        // again when an app asks to share; none reachable: no sharing is offered. Only
        // here, never in tests.
        .with_producer(Box::new(sash_shell::cast_stream::SessionPipeWire::connect(
            None,
        )))
        // The session's polkit agent (docs/polkit-investigation.md): the system bus,
        // only here, never in tests, and only when sash-wm runs the session itself
        // (nested, the session and its password prompts are another desktop's).
        .with_polkit_agent(std::env::var_os("SASH_OWN_SESSION").is_some_and(|v| v == "1"))
        .with_keyring(keyring)
        // The lock screen checks the password through the system's PAM service; only
        // here. logind's lock-session and sleep (the system bus) only when sash-wm runs
        // the session itself: nested, they are the host desktop's.
        .with_lock_pam(Some(sash_shell::pam::Service::system()))
        .with_power(sash_shell::power::systemctl)
        .with_keep_awake(Some(sash_shell::power::KeepAwake::start))
        // The lock screen's look and picture, shared with the login screen: only here.
        .with_login_background(shared.clone())
        .with_logind(std::env::var_os("SASH_OWN_SESSION").is_some_and(|v| v == "1"))
        // What plays, for the lock screen's media card (MPRIS on the session bus,
        // CLAUDE.md, "The media card"); only here, never in tests.
        .with_media(Some(sash_shell::system::media::Media::session()))
        // Your picture as Settings sets it (AccountsService on the system bus), for the
        // launcher and the lock screen (owner, 2026-12-19); only here, never in tests.
        .with_account_picture(
            sash_shell::login_background::own_uid()
                .map(sash_shell::system::account_picture::AccountPicture::system),
        )
        // The other people, for the menu on your name (AccountsService and logind on the
        // system bus; owner, 2026-12-22); only here, never in tests.
        .with_people(
            sash_shell::login_background::own_uid().map(sash_shell::system::people::People::system),
        )
        // Drives plugged in get a notification (owner, 2026-12-19): UDisks2 on the
        // system bus, read as Files reads it; only here, never in tests.
        .with_drives(Some(Box::new(sash_files::drives::UDisks2::system())))
        // "Update apps by themselves" (owner, 2026-12-23): Software without a window, once
        // a day while the setting is on; only here, never in tests, and only when sash-wm
        // runs the session.
        .with_auto_update(
            std::env::var_os("SASH_OWN_SESSION")
                .is_some_and(|v| v == "1")
                .then(|| {
                    Box::new(|| {
                        sash_ui::apps::start_program(
                            "/usr/bin/sash-software",
                            &["--update-closed"],
                        );
                    }) as Box<dyn Fn()>
                }),
        )
        // "Keep the desktop smooth" (owner, 2026-12-23): the user's systemd, only here,
        // never in tests, and only when sash-wm runs the session (nested, the apps' groups
        // are another desktop's).
        .with_reserve(
            std::env::var_os("SASH_OWN_SESSION")
                .is_some_and(|v| v == "1")
                .then(sash_ui::scope::Systemd::system)
                .and_then(sash_shell::system::reserve::Reserve::system),
        )
        // Screenshots go to the user's Pictures, Screenshots (only here: tests pass
        // their own folder or none).
        .with_screenshots(sash_shell::screenshot::user_folder())
        // The screenshot card's Delete puts the picture in the user's Trash (only
        // here: tests pass their own or none).
        .with_screenshot_trash(sash_shell::screenshot::user_trash())
        // A newly installed sash-shell replaces this one (owner, 2026-12-16): the shell
        // exits when its program file is replaced and sash-wm starts the new one. Only
        // here, never in tests.
        .with_update_watch(std::env::current_exe().ok())
        // The battery for the dock's status button, read from the kernel (only here:
        // tests read no power supplies).
        .with_status_watch(Some(sash_shell::system::battery::SYSFS.into()))
        .with_dock_places(std::sync::Arc::new(read_places))
        .with_calendars(calendars())
        .with_brightness(
            sash_shell::system::brightness::Logind::system()
                .map(|l| Box::new(l) as Box<dyn sash_shell::system::brightness::Brightness>),
        )
        // External monitors over DDC/CI (owner, 2026-12-20; only here: tests never
        // open an i2c bus). Without the one-time udev rule nothing opens and sash-wm
        // dims those displays in software.
        .with_displays(Some(Box::new(|wake| {
            sash_shell::system::displays::Displays::system(move || wake())
        })));
    // The desktop folder's items on the wallpaper (owner, 2026-12-15).
    if let Some((folder, positions, data_home)) = desktop_dirs() {
        shell = shell.with_desktop(folder, positions, data_home);
    }
    // At the session's login start only (sash_shell::login): the first wallpaper waits for
    // its picture, and the startup apps start once the shell runs.
    if sash_shell::login::is_login() {
        // Before the startup apps, what every session needs and is not there yet
        // (session_services.rs).
        shell = shell.with_login(Box::new(move || {
            let apps = || {
                sash_shell::login::start_autostart(true);
            };
            match exported {
                Some(bus) => sash_shell::session_services::at_login(
                    bus,
                    std::env::var_os("XDG_RUNTIME_DIR").map(Into::into),
                    // The keyring is opened once, now (owner, 2026-12-27).
                    opening.map(sash_shell::keyring::login::Login::new),
                    apps,
                ),
                None => apps(),
            }
        }));
        // sash-wm takes over from the login screen: its last picture rises off the desktop.
        if let (Some(dir), Some(uid)) = (shared, sash_shell::login_background::own_uid())
            && std::env::var_os(sash_shell::shell::arrival::ARRIVAL_VARIABLE)
                .is_some_and(|v| v == "1")
        {
            shell = shell.with_arrival(&dir, uid);
        }
    }
    let result = Runtime::connect_env(shell, |shell, ctl| shell.start(ctl)).and_then(Runtime::run);
    if let Err(err) = result {
        eprintln!("sash-shell: {err}");
        std::process::exit(1);
    }
    std::process::ExitCode::SUCCESS
}

/// Where Calendar keeps the user's calendars, for the clock panel (read only).
fn calendars() -> Option<std::path::PathBuf> {
    let var = |k: &str| std::env::var(k).ok();
    sash_ui::desktop::data_home(var("XDG_DATA_HOME").as_deref(), var("HOME").as_deref())
        .map(|h| h.join("sash/calendar"))
}
