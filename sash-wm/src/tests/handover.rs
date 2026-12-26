// SPDX-License-Identifier: Apache-2.0

//! The handover from the login screen to the desktop (owner, 2026-12-23), as far as it
//! goes without a display: the login screen's sash-wm that stays when the login is over
//! (greeter.rs), and the desktop's that prepares everything while its output is dark
//! (handover.rs; backend/drm/waiting.rs and takeover.rs have the rules).

use std::{
    io::{ErrorKind, Read, Write},
    os::{
        fd::{AsRawFd, BorrowedFd, IntoRawFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    process::Command,
    time::{Duration, Instant},
};

use nix::fcntl::{FcntlArg, FdFlag, fcntl};
use smithay::backend::input::{ButtonState, KeyState};
use wayland_client::Connection;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
};

use super::{
    client::{TestClient, layer::LayerSpec},
    harness::Harness,
    trust::{Scratch, helper, process_harness, wait_for_list},
};
use crate::{
    backend::drm::Picture,
    greeter::{STAY, STAY_ENV},
    handover::{HANDOVER_FD, Handover},
    trust::Role,
};

/// Runs `command` with `fd` open in it (and nowhere else), named by `variable`.
fn passing(mut command: Command, variable: &str, fd: impl IntoRawFd) -> bool {
    use std::os::fd::{FromRawFd, OwnedFd};
    // SAFETY: `into_raw_fd` gave it up.
    let fd = unsafe { OwnedFd::from_raw_fd(fd.into_raw_fd()) };
    let number = fd.as_raw_fd();
    command.env(variable, number.to_string());
    // SAFETY: fcntl only; `fd` stays open until the helper ended.
    unsafe {
        command.pre_exec(move || {
            let fd = BorrowedFd::borrow_raw(number);
            fcntl(fd, FcntlArg::F_SETFD(FdFlag::empty()))?;
            Ok(())
        });
    }
    command.status().expect("the helper").success()
}

/// main's first steps in a real process: the pipe is taken, a program started then gets
/// neither it nor the variable, and the reader hears R, S and the end.
#[test]
fn the_pipe_is_taken_and_no_program_inherits_it() {
    let dir = Scratch::new();
    let harness = process_harness();
    let (mut reader, writer) = std::io::pipe().expect("a pipe");
    let command = helper("take-handover", &dir.file("list"), &harness);
    assert!(passing(command, HANDOVER_FD, writer));
    let mut heard = Vec::new();
    reader.read_to_end(&mut heard).expect("read");
    assert_eq!(heard, b"RS");

    // Not a pipe, and the wrong end of one.
    let (socket, _other) = UnixStream::pair().expect("a pair");
    let command = helper("refuse-handover", &dir.file("socket"), &harness);
    assert!(passing(command, HANDOVER_FD, socket));
    let (reader, _writer) = std::io::pipe().expect("a pipe");
    let command = helper("refuse-handover", &dir.file("reader"), &harness);
    assert!(passing(command, HANDOVER_FD, reader));
}

#[test]
fn staying_is_asked_for_in_greeter_mode_only() {
    let dir = Scratch::new();
    let harness = process_harness();
    for mode in ["take-stay-greeter", "take-stay-session"] {
        let mut command = helper(mode, &dir.file(mode), &harness);
        command.env(STAY_ENV, "1");
        assert!(command.status().expect("the helper").success(), "{mode}");
    }
}

fn stopped(h: &Harness) -> bool {
    h.server.state.greeter.as_ref().unwrap().stopped
}

fn clients(h: &Harness) -> usize {
    let mut n = 0;
    let backend = h.server.display.handle().backend_handle();
    backend.with_all_clients(|_| n += 1);
    n
}

/// A login screen that stays, with sash-greeter's stand-in running and its screen shown.
fn login_screen(dir: &Scratch) -> (Harness, UnixStream) {
    let mut harness = process_harness();
    let (daemon, ours) = UnixStream::pair().expect("a pair");
    harness.server.state.enter_greeter_mode(Some(ours.into()));
    harness.server.state.login_screen_stays();
    harness.server.state.trust.fake_starts = true;
    let out = dir.file("greeter");
    let command = helper("greeter-accepted", &out, &harness);
    harness.server.state.spawn_greeter(command);
    let list = wait_for_list(&mut harness, &out);
    assert_eq!(list, ["stay=1"], "sash-greeter knows its picture stays");
    assert!(!harness.server.state.keeps_picture(), "it is drawn");
    (harness, daemon)
}

/// sash-dm accepted the login: sash-greeter ends, sash-wm stays. The daemon's socket
/// hangs up (no copy is left here), nothing is drawn from the moment the screen's
/// surface is gone, no client is left or taken, nothing starts, and only the VT switch
/// keys do something.
#[test]
fn the_login_screen_stays_with_its_picture_and_serves_nobody() {
    let dir = Scratch::new();
    let (mut harness, mut daemon) = login_screen(&dir);
    let socket = harness.socket_path();
    // Some other program of the login screen's user.
    let other = UnixStream::connect(&socket).expect("connect");
    harness.run_until("both clients", |h| clients(h) == 2);
    let child = harness.server.state.trust.running[0].0;
    let stat = format!("/proc/{child}/stat");
    assert!(std::fs::exists(&stat).expect("proc"));
    daemon.write_all(b"!").expect("accepted");
    harness.run_until("sash-greeter's end", |h| {
        // Never a moment in which an empty screen would be drawn.
        let there = h
            .server
            .state
            .layers
            .entries
            .iter()
            .any(|e| e.mapped.is_some());
        assert!(there || h.server.state.keeps_picture());
        h.server.state.greeter.as_ref().unwrap().done
    });
    for _ in 0..5 {
        harness.step();
    }
    let state = &mut harness.server.state;
    assert!(state.login_is_over() && state.keeps_picture());
    assert!(state.fatal.is_none());
    assert!(!stopped(&harness), "it stays");
    // The daemon's end: hung up, with nothing said.
    daemon
        .set_read_timeout(Some(Duration::from_secs(5)))
        .expect("a timeout");
    assert_eq!(daemon.read(&mut [0; 8]).expect("the end"), 0);
    assert!(
        super::farewell::hangs_up(&daemon, 5_000u16),
        "no fade: no copy is left"
    );
    drop(daemon);
    // By then sash-greeter is reaped: sash-dm finds sash-wm alone in its session.
    assert!(!std::fs::exists(&stat).expect("proc"), "still a child");
    // Nobody is served.
    assert_eq!(clients(&harness), 0);
    let gone = |mut stream: UnixStream, h: &mut Harness| {
        stream.set_nonblocking(true).expect("non-blocking");
        h.run_until("the connection's end", |_| {
            match stream.read(&mut [0; 64]) {
                Ok(0) => true,
                Ok(_) => false,
                Err(err) => err.kind() != ErrorKind::WouldBlock,
            }
        });
    };
    gone(other, &mut harness);
    let late = UnixStream::connect(&socket).expect("the socket is still there");
    gone(late, &mut harness);
    assert_eq!(clients(&harness), 0);
    // Nothing starts.
    harness.server.state.start_greeter();
    assert_eq!(harness.server.state.trust.instances(Role::Greeter), 0);
    // Keys: only the VT switch.
    let switched = std::rc::Rc::new(std::cell::Cell::new(0));
    let seen = switched.clone();
    harness.server.state.vt_switch = Some(Box::new(move |vt| seen.set(vt)));
    let (ctrl, alt, f2, a) = (29, 56, 60, 30);
    harness.key(a, KeyState::Pressed);
    harness.key(a, KeyState::Released);
    harness.button(crate::seat::BTN_LEFT, ButtonState::Pressed);
    harness.button(crate::seat::BTN_LEFT, ButtonState::Released);
    for key in [ctrl, alt, f2] {
        harness.key(key, KeyState::Pressed);
    }
    assert_eq!(switched.get(), 2);
    assert!(!stopped(&harness));
    // It is left as after any login (main.rs) once it is told to go.
    assert!(harness.server.state.hands_over());
}

/// Nobody ends it: it ends by itself after STAY, and not before.
#[test]
fn the_login_screen_ends_at_its_own_deadline() {
    let mut harness = Harness::new();
    harness.timeout = STAY * 3;
    harness.server.state.enter_greeter_mode(None);
    harness.server.state.login_screen_stays();
    harness.server.state.greeter.as_mut().unwrap().pid = Some(4242);
    let start = Instant::now();
    harness.server.state.greeter_exited(4242, true);
    assert!(!stopped(&harness));
    harness.run_until("its end", |h| stopped(h));
    assert!(start.elapsed() >= STAY, "{:?}", start.elapsed());
    assert!(harness.server.state.fatal.is_none());
    assert!(harness.server.state.hands_over());
}

/// Without SASH_DM_STAY nothing changed: sash-wm stops with sash-greeter. And a login
/// screen that is to stay still starts a crashed sash-greeter again; its last picture is
/// kept until the new one has drawn.
#[test]
fn staying_changes_nothing_else() {
    let mut harness = Harness::new();
    harness.server.state.enter_greeter_mode(None);
    harness.server.state.greeter.as_mut().unwrap().pid = Some(4242);
    assert!(!harness.server.state.keeps_picture());
    harness.server.state.greeter_exited(4242, true);
    assert!(stopped(&harness) && !harness.server.state.login_is_over());
    assert!(!harness.server.state.keeps_picture());

    let mut harness = Harness::new();
    harness.server.state.enter_greeter_mode(None);
    harness.server.state.login_screen_stays();
    assert!(!harness.server.state.keeps_picture(), "nothing shown yet");
    harness.server.state.greeter.as_mut().unwrap().pid = Some(4242);
    let spec = || LayerSpec::centered(Layer::Overlay, (200, 100), KeyboardInteractivity::None);
    let connections = [(), ()].map(|()| {
        harness
            .server
            .state
            .privileged_connection_for_tests_as(Role::Greeter)
    });
    harness.run_with_remote(move |server| {
        for stream in connections {
            let connection = Connection::from_socket(stream).expect("connection");
            let mut c = TestClient::from_connection(connection);
            c.map_layer(&spec());
            server.on_server(|h| assert!(!h.server.state.keeps_picture()));
            drop(c);
            server.on_server(|h| {
                h.run_until("its surface goes", |h| {
                    h.server.state.layers.entries.is_empty()
                });
                assert!(h.server.state.keeps_picture());
            });
        }
    });
    harness.server.state.greeter_exited(4242, false);
    let greeter = harness.server.state.greeter.as_ref().unwrap();
    assert!(!greeter.done && !stopped(&harness));
    assert!(!harness.server.state.login_is_over(), "a crash is no login");
}

/// The desktop behind the login screen: with its output dark and nothing presented, the
/// shell gets its outputs and draws, which is what READY waits for. Nothing is said to
/// sash-dm by anything but the backend.
#[test]
fn the_shell_draws_while_the_output_is_dark() {
    let mut harness = Harness::new();
    let (mut reader, writer) = std::io::pipe().expect("a pipe");
    let state = &mut harness.server.state;
    state.handover = Some(Handover::for_tests(writer.into()));
    state.idle_session_active(false);
    state.set_output_dark(true);
    state.shell_process.pid = Some(4242);
    harness.presenting = false;
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |server| {
        let connection = Connection::from_socket(stream).expect("connection");
        let mut shell = TestClient::from_connection(connection);
        let spec = LayerSpec::centered(Layer::Background, (200, 100), KeyboardInteractivity::None);
        shell.map_layer(&spec);
        server.on_server(|h| {
            assert_eq!(h.server.state.shell_picture(), Picture::Drawn);
            let handover = h.server.state.handover.as_mut().expect("the handover");
            handover.ready();
            handover.shown();
        });
    });
    let mut heard = Vec::new();
    reader.read_to_end(&mut heard).expect("read");
    assert_eq!(heard, b"RS");
}

/// sash-dm starts Sash behind the login screen only for exactly this command.
#[test]
fn the_session_files_command_is_the_one_sash_dm_knows() {
    let file = include_str!("../../../data/sash.desktop");
    let commands: Vec<&str> = file.lines().filter(|l| l.starts_with("Exec")).collect();
    assert_eq!(commands, ["Exec=/usr/bin/sash-wm --backend drm"]);
}

/// The display is taken while the DRM backend is borrowed: what the state does then
/// (outputs removed, another size, the session active, frames shown) never calls one of
/// the backend's hooks, which would find it busy.
#[test]
fn taking_the_display_never_calls_back_into_the_backend() {
    let size = (800, 600);
    for keep in [0, 1] {
        let outputs = [("DP-1", size, 1.0), ("HDMI-A-1", size, 1.5)];
        let mut harness = Harness::new_with_outputs(&outputs);
        let stream = harness
            .server
            .state
            .privileged_connection_for_tests_as(Role::Shell);
        harness.run_with_remote(move |server| {
            let connection = Connection::from_socket(stream).expect("connection");
            let mut shell = TestClient::from_connection(connection);
            for _ in 0..3 {
                shell.map_window();
            }
            let spec = LayerSpec::centered(Layer::Top, (200, 100), KeyboardInteractivity::OnDemand);
            shell.map_layer(&spec);
            server.on_server(move |h| take_while_busy(h, keep));
        });
    }
}

fn take_while_busy(h: &mut Harness, keep: usize) {
    use std::{cell::RefCell, rc::Rc};
    let backend = Rc::new(RefCell::new(0));
    let called: Rc<RefCell<Vec<&str>>> = Rc::default();
    let hook = |name: &'static str| {
        let (backend, called) = (backend.clone(), called.clone());
        move || match backend.try_borrow_mut() {
            Ok(mut free) => *free += 1,
            Err(_) => called.borrow_mut().push(name),
        }
    };
    let (all, lit) = (h.outputs.clone(), [h.outputs[keep].clone()]);
    let state = &mut h.server.state;
    let (warmth, dim) = (hook("night light"), hook("brightness"));
    state.night_light.set = Some(Box::new(move |_| {
        warmth();
        true
    }));
    state.brightness.set = Some(Box::new(move |_, _| {
        dim();
        Some(true)
    }));
    let (screen, mode, input) = (hook("screen"), hook("mode"), hook("input"));
    state.idle.set_screen = Some(Box::new(move |_, off| {
        screen();
        off
    }));
    state.monitor.set_mode = Some(Box::new(move |_, _, _| {
        mode();
        None
    }));
    state.input_settings = Some(Box::new(move |_| input()));
    state.settings.values.night_light = crate::night_light::Mode::On;
    state.idle_session_active(false);
    state.set_output_dark(true);
    // The hooks are the ones the state calls.
    state.update_night_light();
    state.apply_all_brightness();
    assert_eq!(*backend.borrow(), 3);

    let busy = backend.borrow_mut();
    crate::output::set_size(&lit[0], (1024, 768).into());
    let m = state.windows.monitor_of_output(&lit[0]).expect("a monitor");
    state.set_monitor_area(m, crate::output::logical_size(&lit[0]));
    crate::backend::drm::tell(state, &all, &lit);
    assert_eq!(state.windows.monitors().len(), 1);
    assert!(!state.idle.away, "the session is active");
    state.ramp_brightness(&lit[0].name());
    state.flush_pending_arrange();
    state.frame_started();
    state.frame_presented(&lit[0]);
    state.request_redraw();
    drop(busy);
    assert_eq!(*called.borrow(), Vec::<&str>::new());
}
