// SPDX-License-Identifier: Apache-2.0

/// Records a debug event (feature `debug-record`, docs/DEBUG.md); expands to nothing
/// without the feature. `record!(state, "kind", "field" => value, ...)`; the values
/// are only evaluated while recording is on.
macro_rules! record {
    ($state:expr, $kind:expr $(, $key:literal => $value:expr)* $(,)?) => {
        #[cfg(feature = "debug-record")]
        {
            if $state.recorder.is_some() {
                let fields = vec![$(($key, crate::record::Json::from($value))),*];
                if let Some(recorder) = $state.recorder.as_mut() {
                    recorder.push($kind, fields);
                }
            }
        }
    };
}

/// Sets the reason the recorder gives for the next layout and focus changes (feature
/// `debug-record`); nothing without the feature.
macro_rules! record_context {
    ($state:expr, $context:expr) => {
        #[cfg(feature = "debug-record")]
        {
            if let Some(recorder) = $state.recorder.as_mut() {
                recorder.set_context($context);
            }
        }
    };
}

mod activation;
mod arrival;
mod backend;
mod blur;
mod brightness;
#[cfg(debug_assertions)]
mod capture;
mod clients;
mod cursor;
mod cursor_theme;
mod data_device;
mod decorations;
mod display_mode;
mod dmabuf;
mod emoji;
mod farewell;
mod file_chooser;
mod files;
mod focus;
mod force_quit;
mod gallery;
mod ghosts;
mod glass_shadow;
mod glyphs;
mod grab;
mod greeter;
mod handover;
mod idle;
mod image_capture;
mod kde_decoration;
mod keybinds;
mod launch;
mod layer_shell;
mod layout;
mod limits;
mod menu_previews;
mod monitors;
mod motion;
mod night_light;
mod output;
mod plain;
mod pointer_lock;
mod popups;
mod programs;
#[cfg(feature = "debug-record")]
mod record;
mod render;
mod rounded;
mod sash_protocols;
mod screen_reader;
mod screenshot;
pub mod seat;
mod server;
mod session_end;
mod session_lock;
mod session_log;
mod settings;
mod shell;
mod shell_output;
mod shell_process;
mod show_desktop;
mod signals;
mod software;
mod stall;
mod state;
mod surface;
mod surface_hints;
mod switcher;
mod syncobj;
#[cfg(debug_assertions)]
mod synthetic;
mod system_monitor;
mod terminal;
#[cfg(test)]
mod tests;
mod text_editor;
mod text_input;
mod titles;
mod traffic;
mod trust;
mod window_bar;
mod window_list;
mod window_menu;
mod windows;
mod workspace;
mod workspace_switcher;
mod xdg_hints;
mod xwayland;
mod xwayland_clipboard;
mod xwayland_display;

use std::time::{Duration, Instant};

use smithay::reexports::calloop::{
    EventLoop, ping,
    signals::{Signal, Signals},
    timer::{TimeoutAction, Timer},
};
use tracing_subscriber::{EnvFilter, layer::SubscriberExt, util::SubscriberInitExt};

use crate::server::Server;

/// Which backend runs: nested in another session, or on the hardware.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Backend {
    Winit,
    Drm,
}

#[derive(Debug, PartialEq, Eq)]
struct Args {
    /// `--backend`; without it, `choose_backend` decides.
    backend: Option<Backend>,
    /// `--greeter`: the login screen's compositor (greeter.rs).
    greeter: bool,
    /// Debug builds: quit after this long (a watchdog for the first DRM runs).
    exit_after: Option<Duration>,
    /// Debug builds: `--mode WxH@R`, the DRM mode to use instead of the selection rule.
    #[cfg(debug_assertions)]
    mode: Option<backend::drm::ModeRequest>,
}

#[cfg(debug_assertions)]
const USAGE: &str =
    "usage: sash-wm [--backend winit|drm] [--greeter] [--exit-after <seconds>] [--mode WxH@R]";
#[cfg(not(debug_assertions))]
const USAGE: &str = "usage: sash-wm [--backend winit|drm] [--greeter]";

fn parse_args(args: impl IntoIterator<Item = String>) -> Result<Args, String> {
    let mut parsed = Args {
        backend: None,
        greeter: false,
        exit_after: None,
        #[cfg(debug_assertions)]
        mode: None,
    };
    let mut args = args.into_iter();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--backend" => {
                parsed.backend = match args.next().as_deref() {
                    Some("winit") => Some(Backend::Winit),
                    Some("drm") => Some(Backend::Drm),
                    _ => return Err(format!("--backend takes winit or drm\n{USAGE}")),
                }
            }
            "--greeter" => parsed.greeter = true,
            "--exit-after" if cfg!(debug_assertions) => {
                let seconds: u64 = args
                    .next()
                    .and_then(|s| s.parse().ok())
                    .filter(|s| *s > 0)
                    .ok_or_else(|| format!("--exit-after takes a number of seconds\n{USAGE}"))?;
                parsed.exit_after = Some(Duration::from_secs(seconds));
            }
            "--exit-after" => return Err("--exit-after exists in debug builds only".into()),
            #[cfg(debug_assertions)]
            "--mode" => {
                let request = args
                    .next()
                    .and_then(|text| backend::drm::ModeRequest::parse(&text))
                    .ok_or_else(|| format!("--mode takes WxH@R, e.g. 5120x1440@60\n{USAGE}"))?;
                parsed.mode = Some(request);
            }
            "--help" | "-h" => return Err(USAGE.into()),
            other => return Err(format!("unknown argument {other}\n{USAGE}")),
        }
    }
    Ok(parsed)
}

/// The backend when `--backend` is not given: nested (winit) inside a Wayland or X11
/// session; DRM in a local console session, where logind sets XDG_SESSION_ID, XDG_SEAT
/// and XDG_VTNR (a remote login has no seat or VT). Empty variables count as unset.
const REMOTE_LOGIN: &str = "DRM needs a local console session; this looks like a remote login";

fn choose_backend(
    explicit: Option<Backend>,
    env: impl Fn(&str) -> Option<std::ffi::OsString>,
) -> Result<Backend, String> {
    let set = |name: &str| env(name).is_some_and(|value| !value.is_empty());
    match explicit {
        Some(backend) => Ok(backend),
        None if set("WAYLAND_DISPLAY") || set("DISPLAY") => Ok(Backend::Winit),
        None if set("XDG_SESSION_ID") && set("XDG_SEAT") && set("XDG_VTNR") => Ok(Backend::Drm),
        None => Err(REMOTE_LOGIN.into()),
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Before anything starts a thread: that would be ended by them at once.
    signals::block()?;
    let start_time = Instant::now();
    let args = parse_args(std::env::args().skip(1))?;
    // The display manager's socket, before anything starts a thread or a program.
    let daemon = greeter::take_daemon_socket(args.greeter)?;
    let stay = greeter::take_stay(args.greeter);
    let handover = handover::take();

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    // Smithay's X11 window manager names MIME types and windows in its log lines below
    // errors; client text is never logged (xwayland.rs).
    let filter = filter.add_directive(
        "smithay::xwayland=error"
            .parse()
            .expect("a valid log directive"),
    );
    let backend = choose_backend(args.backend, |name| std::env::var_os(name))?;
    if args.greeter && backend == Backend::Drm && daemon.is_none() {
        // Before the display is touched: nobody could log in.
        return Err("--greeter is started by the display manager, sash-dm".into());
    }
    // The session's own log (session_log.rs): only a session on the console, never the
    // login screen (it writes no state).
    let session_log = (matches!(backend, Backend::Drm) && !args.greeter)
        .then(session_log::dir)
        .flatten()
        .map(|dir| session_log::SessionLog::start(&dir));
    let (session_log, log_error) = match session_log {
        Some(Ok(log)) => (Some(log), None),
        Some(Err(err)) => (None, Some(err)),
        None => (None, None),
    };
    let log = session_log.as_ref().map(session_log::SessionLog::handle);
    let console = tracing_subscriber::fmt::layer();
    // The log also goes to the recorder's ring (log.txt of a bundle).
    #[cfg(feature = "debug-record")]
    let console = console.with_writer(record::LogWriter::default);
    tracing_subscriber::registry()
        .with(filter)
        .with(console)
        .with(log.clone().map(session_log::layer))
        .init();
    session_log::log_panics(log.clone());
    if let Some(err) = log_error {
        tracing::warn!(%err, "this session's log is not kept");
    }
    tracing::info!(
        ?backend,
        chosen_by = if args.backend.is_some() {
            "--backend"
        } else {
            "environment"
        },
        "backend"
    );

    // Only a session on the console is handed the display; dropping the pipe closes it.
    let handover = match handover {
        Ok(handover) => handover.filter(|_| backend == Backend::Drm && !args.greeter),
        Err(why) => {
            tracing::warn!(why, "{} is ignored", handover::HANDOVER_FD);
            None
        }
    };
    let inherited = Inherited {
        daemon,
        stay: stay && backend == Backend::Drm,
        handover,
    };

    // Dropped after everything in `run`, which gives the display back: it waits for what the
    // end of the session started (session_end.rs). Never nested, never for the login screen.
    let mut session_end = (matches!(backend, Backend::Drm) && !args.greeter)
        .then(programs::systemctl)
        .flatten()
        .zip(std::env::var_os("XDG_RUNTIME_DIR"))
        .and_then(|(systemctl, dir)| session_end::SessionEnd::new(&systemctl, dir.as_ref()));
    let result = run(args, backend, start_time, log, inherited, &mut session_end);
    if let Err(err) = &result {
        // Also returned (stderr), which a login manager may show or lose.
        tracing::error!(%err, "sash-wm ended with an error");
    }
    drop(session_end);
    // Everything of the session is dropped by now; the last lines are written.
    drop(session_log);
    result
}

/// What the display manager handed sash-wm.
struct Inherited {
    /// The login screen: the socket sash-greeter talks to it on.
    daemon: Option<std::os::fd::OwnedFd>,
    /// The login screen: it stays when the login is over.
    stay: bool,
    /// The desktop: the login screen is still in front (handover.rs).
    handover: Option<handover::Handover>,
}

fn run(
    args: Args,
    backend: Backend,
    start_time: Instant,
    log: Option<session_log::Handle>,
    inherited: Inherited,
    session_end: &mut Option<session_end::SessionEnd>,
) -> Result<(), Box<dyn std::error::Error>> {
    let mut event_loop: EventLoop<Server> = EventLoop::try_new()?;
    // Dropped before the event loop, after everything else.
    let _ending = signals::Ending;
    let signalled = std::rc::Rc::new(std::cell::Cell::new(false));
    // SIGTERM, SIGINT and SIGHUP (the terminal went away) end the event loop, so
    // everything is dropped in order and the session gives the display and input back.
    // They were blocked from the start (signals.rs), so one during startup is a clean,
    // logged exit too.
    event_loop
        .handle()
        .insert_source(
            Signals::new(&[Signal::SIGTERM, Signal::SIGINT, Signal::SIGHUP])?,
            {
                let signalled = signalled.clone();
                move |event, _, server| {
                    signalled.set(true);
                    tracing::info!(signal = ?event.signal(), "quitting");
                    server.state.loop_signal.stop();
                }
            },
        )
        .map_err(|err| err.error)?;
    let (redraw, redraw_requests) = ping::make_ping()?;
    let modifier = match backend {
        Backend::Winit => backend::winit::MODIFIER,
        Backend::Drm => backend::drm::MODIFIER,
    };
    let mut server = Server::new(&event_loop, redraw, start_time, modifier)?;
    tracing::info!(socket = ?server.socket_name, "listening on wayland socket");
    // Debug recording, if SASH_DEBUG_RECORD is set (feature debug-record).
    #[cfg(feature = "debug-record")]
    record::install(&mut server.state)?;

    let greeter = args.greeter;
    let Inherited {
        daemon,
        stay,
        handover,
    } = inherited;
    server.state.handover = handover;
    match backend {
        Backend::Winit => {
            backend::winit::start(&event_loop, &mut server.state, redraw_requests)?;
            start_programs(&mut server.state, greeter, backend, log, (daemon, stay));
        }
        Backend::Drm => {
            // The shell (or the login screen) loads while the GPU is set up. It is not
            // served before the event loop runs, and by then every global exists.
            server.state.backend_starting();
            if server.state.handover.is_some() {
                // The login screen's picture rises off the desktop (arrival.rs).
                server.state.arrival.get_mut().expect();
            }
            start_programs(&mut server.state, greeter, backend, log, (daemon, stay));
            let options = backend::drm::Options {
                kept_modes: !args.greeter,
                #[cfg(debug_assertions)]
                mode: args.mode,
            };
            let started = match server.state.fatal.take() {
                // No login screen to show: the display is not touched.
                Some(reason) => Err(reason.into()),
                None => {
                    backend::drm::start(&event_loop, &mut server.state, redraw_requests, options)
                }
            };
            if let Err(err) = started {
                server.state.backend_failed();
                server.state.stop_xwayland();
                return Err(err);
            }
            server.state.backend_started();
        }
    }
    // The settings (settings.rs), now that the outputs and the input settings' way to
    // the devices exist; no client has been served yet.
    if greeter {
        server.state.apply_every_setting();
    } else {
        server.state.load_settings();
        server.state.sync_screen_reader();
    }

    if let Some(after) = args.exit_after {
        tracing::info!(
            seconds = after.as_secs(),
            "--exit-after: quitting after the delay"
        );
        event_loop
            .handle()
            .insert_source(Timer::from_duration(after), |_, _, server| {
                tracing::info!("--exit-after reached; quitting");
                server.state.loop_signal.stop();
                TimeoutAction::Drop
            })
            .map_err(|err| err.error)?;
    }

    // Debug builds: synthetic input, never while a login screen takes passwords.
    // (Kept until sash-wm exits, then its file is removed.)
    #[cfg(debug_assertions)]
    let _synthetic = if args.greeter {
        None
    } else {
        let file = synthetic::listen(&event_loop, &server.socket_name)?;
        tracing::info!(path = %file.path().display(), "synthetic input socket (debug build)");
        Some(file)
    };
    #[cfg(not(debug_assertions))]
    {
        use nix::sys::signal::{SigHandler, Signal, signal};
        // Safety: installs SIG_IGN, which runs no code in the signal context. Debug builds
        // use SIGUSR1 for the offscreen capture; release builds ignore it.
        unsafe { signal(Signal::SIGUSR1, SigHandler::SigIgn) }?;
    }

    if server.state.fatal.is_none() {
        // (Something fatal before the loop runs would be lost: `run` forgets a stop.)
        stall::watch(&event_loop.handle());
        event_loop.run(None, &mut server, |server| {
            server.flush();
            stall::turn_ended();
        })?;
    }
    if let Some(end) = session_end {
        end.over(server.state.fatal.is_none() && !signalled.get());
    }
    // The login screen is done: the session that starts next takes the display as it is.
    // Every other way out restores the console.
    if server.state.hands_over()
        && let Some(leave) = server.state.leave_display.take()
        && leave()
    {
        server.state.stop_xwayland();
        tracing::info!("sash-wm stopped");
        exit_now();
    }
    // Xwayland's display files go with it (the event loop's sources are not dropped).
    server.state.stop_xwayland();
    if let Some(reason) = server.state.fatal.take() {
        // Everything is dropped on the way out (the session gives the display back).
        tracing::error!("sash-wm stopped: {reason}");
        return Err(reason.into());
    }
    tracing::info!("sash-wm stopped");
    Ok(())
}

/// Starts what sash-wm shows: the dock, the launcher and the wallpaper, or the login
/// screen (programs.rs: the fixed list).
fn start_programs(
    state: &mut state::Sash,
    greeter: bool,
    backend: Backend,
    log: Option<session_log::Handle>,
    (daemon, stay): (Option<std::os::fd::OwnedFd>, bool),
) {
    if greeter {
        // The login screen only: no settings read or written, no shell (greeter.rs).
        state.enter_greeter_mode(daemon);
        if stay {
            state.login_screen_stays();
        }
        state.start_greeter();
        return;
    }
    state.shell_process.log = log;
    // Only a session on the console is a login (autostart entries start once).
    let session = matches!(backend, Backend::Drm);
    state.shell_process.login = session;
    state.shell_process.own_session = session;
    // The screen reader only in a session sash-wm runs (screen_reader.rs).
    state.screen_reader.allowed = session;
    // X11 apps (xwayland.rs): started before the shell, so DISPLAY is known to
    // everything sash-wm and the shell start.
    state.start_xwayland();
    state.start_shell();
}

/// The login screen is done and the display given up: the process ends here, without
/// taking the renderer apart first (about 110 ms on the owner's machine). The kernel
/// frees the GPU, input and session descriptors as for any process that ends; the only
/// child, sash-greeter, has been reaped, and nothing is waiting to be written.
fn exit_now() -> ! {
    use std::io::Write;
    let _ = std::io::stdout().flush();
    // SAFETY: ends the process. Not `exit`: that would run the GPU libraries' exit
    // handlers while their threads may still run.
    unsafe { nix::libc::_exit(0) }
}

#[cfg(test)]
mod args_tests {
    use super::*;

    fn parse(args: &[&str]) -> Result<Args, String> {
        parse_args(args.iter().map(|s| s.to_string()))
    }

    #[test]
    fn backends_and_watchdog() {
        assert_eq!(parse(&[]).unwrap().backend, None);
        assert_eq!(
            parse(&["--backend", "drm"]).unwrap().backend,
            Some(Backend::Drm)
        );
        assert_eq!(
            parse(&["--backend", "winit"]).unwrap().backend,
            Some(Backend::Winit)
        );
        assert!(parse(&["--backend", "x11"]).is_err());
        assert!(parse(&["--backend"]).is_err());
        assert!(parse(&["--frobnicate"]).is_err());
        let watchdog = parse(&["--backend", "drm", "--exit-after", "20"]);
        if cfg!(debug_assertions) {
            assert_eq!(watchdog.unwrap().exit_after, Some(Duration::from_secs(20)));
            assert!(parse(&["--exit-after", "0"]).is_err());
            assert!(parse(&["--exit-after", "soon"]).is_err());
        } else {
            assert!(watchdog.is_err(), "debug builds only");
        }
    }

    /// Debug recording is never on unless asked for: the feature is not a default one.
    #[test]
    fn debug_recording_is_off_by_default() {
        let manifest = include_str!("../Cargo.toml");
        let features = manifest
            .split("[features]")
            .nth(1)
            .expect("a [features] section")
            .split("\n[")
            .next()
            .unwrap();
        let default = features
            .lines()
            .find(|l| l.trim_start().starts_with("default"))
            .expect("a default feature list");
        assert_eq!(default.trim(), "default = []", "nothing is on by default");
        assert!(features.contains("debug-record = []"));
    }

    /// --greeter is a release flag; it never brings --exit-after into a release build.
    #[test]
    fn greeter_flag() {
        assert!(!parse(&[]).unwrap().greeter);
        assert!(parse(&["--greeter"]).unwrap().greeter);
        assert!(parse(&["--greeter", "--backend", "drm"]).unwrap().greeter);
        let watchdog = parse(&["--greeter", "--exit-after", "20"]);
        assert_eq!(watchdog.is_ok(), cfg!(debug_assertions));
    }

    #[test]
    fn mode_flag_in_debug_builds_only() {
        let parsed = parse(&["--backend", "drm", "--mode", "5120x1440@60"]);
        #[cfg(debug_assertions)]
        {
            assert_eq!(
                parsed.unwrap().mode,
                Some(backend::drm::ModeRequest {
                    width: 5120,
                    height: 1440,
                    refresh: 60
                })
            );
            assert!(parse(&["--mode", "5120x1440"]).is_err());
            assert!(parse(&["--mode"]).is_err());
        }
        #[cfg(not(debug_assertions))]
        assert!(parsed.unwrap_err().starts_with("unknown argument --mode"));
    }

    #[test]
    fn backend_from_the_environment() {
        let env = |vars: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                vars.iter()
                    .find(|(n, _)| *n == name)
                    .map(|(_, v)| std::ffi::OsString::from(v))
            }
        };
        let auto = |vars| choose_backend(None, env(vars));
        // Inside a Wayland or X11 session: nested.
        assert_eq!(
            auto(&[("WAYLAND_DISPLAY", "wayland-1")]),
            Ok(Backend::Winit)
        );
        assert_eq!(auto(&[("DISPLAY", ":0")]), Ok(Backend::Winit));
        assert_eq!(
            auto(&[("WAYLAND_DISPLAY", "wayland-1"), ("XDG_SESSION_ID", "3")]),
            Ok(Backend::Winit),
            "a desktop session also has a login session"
        );
        // A local console session (logind sets all three): DRM.
        const CONSOLE: &[(&str, &str)] = &[
            ("XDG_SESSION_ID", "3"),
            ("XDG_SEAT", "seat0"),
            ("XDG_VTNR", "3"),
        ];
        assert_eq!(auto(CONSOLE), Ok(Backend::Drm));
        assert_eq!(
            auto(&[
                ("WAYLAND_DISPLAY", ""),
                ("DISPLAY", ""),
                ("XDG_SESSION_ID", "3"),
                ("XDG_SEAT", "seat0"),
                ("XDG_VTNR", "3"),
            ]),
            Ok(Backend::Drm),
            "empty display variables count as unset"
        );
        // A remote login (SSH: a session, but no seat and no VT), or no session at all:
        // the remote-login message.
        let remote = Err(REMOTE_LOGIN.to_string());
        assert_eq!(auto(&[("XDG_SESSION_ID", "3")]), remote);
        assert_eq!(
            auto(&[("XDG_SESSION_ID", "3"), ("XDG_SEAT", "seat0")]),
            remote
        );
        assert_eq!(auto(&[("XDG_SESSION_ID", "3"), ("XDG_VTNR", "3")]), remote);
        assert_eq!(
            auto(&[
                ("XDG_SESSION_ID", "3"),
                ("XDG_SEAT", "seat0"),
                ("XDG_VTNR", "")
            ]),
            remote
        );
        assert_eq!(auto(&[]), remote);
        // --backend overrides the environment either way.
        assert_eq!(
            choose_backend(Some(Backend::Drm), env(&[("WAYLAND_DISPLAY", "wayland-1")])),
            Ok(Backend::Drm)
        );
        assert_eq!(
            choose_backend(Some(Backend::Winit), env(&[])),
            Ok(Backend::Winit)
        );
    }
}
