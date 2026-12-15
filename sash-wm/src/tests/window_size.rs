// SPDX-License-Identifier: Apache-2.0

//! sash-ui's `Ctl::request_window_size` against sash-wm (the Calculator growing for
//! Scientific and its History pane; docs/plan.md "Calculator, as built"): a floating
//! window takes the new size, and a later configure does not take it back; a tiled
//! window keeps the size sash-wm gave it.

use std::time::{Duration, Instant};

use sash_ui::{
    Canvas,
    app::{App, Ctl, Event, Runtime, SurfaceId, Waker, WindowSpec},
};

use super::{client::TestClient, harness::Harness};
use crate::{
    layout::{Mode, WindowId},
    trust::Role,
};

/// A window that asks for `want` when woken.
#[derive(Default)]
struct Grower {
    surface: Option<SurfaceId>,
    waker: Option<Waker>,
    want: Option<(u32, u32)>,
}

impl Grower {
    fn start(&mut self, ctl: &mut Ctl) {
        self.surface = Some(ctl.create_window(WindowSpec {
            title: "Grower".into(),
            app_id: "grower".into(),
            size: (377, 518),
            min_size: (377, 518),
            own_bar: false,
        }));
        self.waker = Some(ctl.waker());
    }
}

impl App for Grower {
    fn draw(&mut self, _surface: SurfaceId, _canvas: &mut Canvas) {}

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        if let Event::Woken { .. } = event
            && let (Some(s), Some(size)) = (self.surface, self.want.take())
        {
            ctl.request_window_size(s, size);
        }
    }
}

fn pump(rt: &mut Runtime<Grower>, what: &str, done: impl Fn(&mut Runtime<Grower>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("grower");
    }
}

fn settle(rt: &mut Runtime<Grower>) {
    for _ in 0..20 {
        rt.dispatch(Some(Duration::from_millis(5))).expect("grower");
    }
}

fn grow(rt: &mut Runtime<Grower>, size: (u32, u32)) {
    rt.app_mut().want = Some(size);
    rt.app().waker.as_ref().unwrap().wake(1);
}

fn layout_width(server: &super::harness::Remote) -> i32 {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let r = h.server.state.windows.layout.rect_of(WindowId(1)).unwrap();
        let _ = tx.send(r.w);
    });
    rx.recv().unwrap()
}

#[test]
fn a_floating_window_takes_the_size_it_asks_for() {
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1000).into());
    let socket = harness.socket_path();
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Calculator);
    harness.run_with_remote(move |server| {
        server.on_server(|h| {
            h.server
                .state
                .windows
                .layout
                .set_default_mode(Mode::Floating)
        });
        let mut rt =
            Runtime::connect(stream, Grower::default(), |a, ctl| a.start(ctl)).expect("the window");
        pump(&mut rt, "the window", |rt| rt.size(1).is_some());
        settle(&mut rt);
        assert_eq!(rt.size(1), Some((377, 518)));
        let before = layout_width(&server);
        grow(&mut rt, (610, 518));
        pump(&mut rt, "the new size", |rt| rt.size(1) == Some((610, 518)));
        settle(&mut rt);
        assert_eq!(layout_width(&server), before + 233, "sash-wm took it");
        // Another window takes the focus: its configure keeps the new size.
        let mut other = TestClient::connect(&socket);
        let _w = other.map_window();
        other.roundtrip();
        settle(&mut rt);
        assert_eq!(rt.size(1), Some((610, 518)));
        assert_eq!(layout_width(&server), before + 233);
    });
}

#[test]
fn a_tiled_window_keeps_its_tile() {
    let mut harness = Harness::new();
    harness.server.state.set_layout_area((1600, 1000).into());
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Calculator);
    harness.run_with_remote(move |server| {
        let mut rt =
            Runtime::connect(stream, Grower::default(), |a, ctl| a.start(ctl)).expect("the window");
        pump(&mut rt, "the window", |rt| rt.size(1).is_some());
        settle(&mut rt);
        let tiled = rt.size(1);
        let before = layout_width(&server);
        grow(&mut rt, (610, 518));
        settle(&mut rt);
        assert_eq!(rt.size(1), tiled, "a tile keeps its size");
        assert_eq!(layout_width(&server), before);
    });
}
