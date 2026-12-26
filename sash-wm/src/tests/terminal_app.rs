// SPDX-License-Identifier: Apache-2.0

//! The Terminal's window on its role's privileged connection, with real presses through
//! sash-wm: the plus and the three dots of its row, in a tile with one tab too (owner,
//! 2026-12-26). Its shell is /bin/sh with a fixed script in a scratch folder.

use std::time::{Duration, Instant};

use sash_terminal::{
    app::{Do, TerminalApp},
    shell::{Spec, environment},
};
use sash_ui::app::Runtime;
use smithay::backend::input::ButtonState;

use super::{
    client::TestClient,
    harness::{Harness, Remote},
    trust::Scratch,
};
use crate::{
    layout::{Rect, WindowId},
    seat::BTN_LEFT,
    trust::Role,
};

type Window = Runtime<TerminalApp>;

const TERMINAL: WindowId = WindowId(1);

fn settle(rt: &mut Window) {
    for _ in 0..20 {
        rt.dispatch(Some(Duration::from_millis(5)))
            .expect("the Terminal");
    }
}

fn shown(server: &Remote) -> Rect {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let layout = &h.server.state.windows.layout;
        let _ = tx.send(layout.shown_rect(TERMINAL).expect("it shows"));
    });
    rx.recv().unwrap()
}

/// A press and a release in the middle of the control that does `what`.
fn click(server: &Remote, rt: &mut Window, what: Do) {
    let node = rt.app().control(what);
    let node = node.unwrap_or_else(|| panic!("no {what:?} to press"));
    let r = rt.app().ui.tree().get(node).unwrap().rect();
    // Its surface starts inside the outline.
    let at = shown(server);
    let x = f64::from(at.x + 1 + r.x + r.w / 2);
    let y = f64::from(at.y + 1 + r.y + r.h / 2);
    server.on_server(move |h| {
        h.pointer_to(x - 3.0, y);
        h.pointer_to(x, y);
    });
    settle(rt);
    server.on_server(|h| h.button(BTN_LEFT, ButtonState::Pressed));
    settle(rt);
    server.on_server(|h| h.button(BTN_LEFT, ButtonState::Released));
    settle(rt);
}

/// The columns and lines, and how often the shell was told others.
fn size(rt: &mut Window) -> ((usize, usize), u32) {
    let grid = rt.app_mut().engine().size();
    let told = rt.app().shell().expect("it runs").times_resized();
    ((grid.columns, grid.lines), told)
}

#[test]
fn a_tile_with_one_tab_leads_to_a_second() {
    let dir = Scratch::new();
    let home = dir.file("home");
    std::fs::create_dir_all(&home).unwrap();
    let vars = [("PATH", "/usr/bin:/bin"), ("HOME", home.to_str().unwrap())];
    let vars = vars.map(|(k, v)| (k.into(), v.into())).to_vec();
    let spec = Spec {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), "exec sleep 600".into()],
        env: environment(vars, std::path::Path::new("/bin/sh")),
        folder: home,
        cores: None,
    };
    let mut harness = Harness::new();
    harness.timeout = Duration::from_secs(60);
    harness.server.state.set_layout_area((1600, 1000).into());
    let socket = harness.socket_path();
    let state = &mut harness.server.state;
    let stream = state.privileged_connection_for_tests_as(Role::Terminal);
    harness.run_with_remote(move |server| {
        let app = TerminalApp::new(spec);
        let mut rt = Runtime::connect(stream, app, |a, ctl| a.start(ctl)).expect("the Terminal");
        let deadline = Instant::now() + Duration::from_secs(5);
        while rt.app().shell().is_none() {
            assert!(Instant::now() < deadline, "its shell never started");
            settle(&mut rt);
        }
        // Beside it another window: half the screen each, one change.
        let before = size(&mut rt).1;
        let mut other = TestClient::connect(&socket);
        let _w = other.map_window();
        other.roundtrip();
        settle(&mut rt);
        let tiled = size(&mut rt);
        assert_eq!(tiled.1, before + 1, "told once");

        // The dots open their menu, and close it.
        assert_eq!(rt.app().tab_names().len(), 1);
        click(&server, &mut rt, Do::Menu);
        assert!(rt.app().control(Do::Clear).is_some(), "the menu is open");
        click(&server, &mut rt, Do::Menu);
        assert!(rt.app().control(Do::Clear).is_none(), "and closed");

        // A tile that floats keeps its place, and so its lines: nothing to tell.
        for _ in 0..2 {
            server.on_server(|h| {
                h.server.state.windows.layout.float_all();
                h.server.state.arrange();
            });
            settle(&mut rt);
            assert_eq!(size(&mut rt), tiled, "floating");
            server.on_server(|h| {
                h.server.state.windows.layout.tile_all();
                h.server.state.arrange();
            });
            settle(&mut rt);
            assert_eq!(size(&mut rt), tiled, "in its tile again");
        }

        // From a floating window of another size and back: once each way.
        server.on_server(|h| {
            let layout = &mut h.server.state.windows.layout;
            layout.float_all();
            layout.set_floating_rect(TERMINAL, Rect::new(60, 40, 900, 700));
            h.server.state.arrange();
        });
        settle(&mut rt);
        assert_eq!(size(&mut rt).1, tiled.1 + 1);
        server.on_server(|h| {
            h.server.state.windows.layout.tile_all();
            h.server.state.arrange();
        });
        settle(&mut rt);
        assert_eq!(size(&mut rt), (tiled.0, tiled.1 + 2));

        // The plus makes the second tab.
        click(&server, &mut rt, Do::NewTab);
        assert_eq!(rt.app().tab_names().len(), 2, "the plus");
        assert_eq!(size(&mut rt).0, tiled.0, "the lines stay");
    });
}
