// SPDX-License-Identifier: Apache-2.0

//! sash-ui's input regions (owner, 2026-12-20, the notifications' shadows): a layer
//! surface that sets one (`Ctl::set_input_region`) takes the pointer only there; over
//! the rest of it the pointer reaches the window below. `None` gives the whole surface
//! back.

use std::time::{Duration, Instant};

use sash_ui::{
    Canvas, Edges, Keyboard, Layer, PanelSpec, Pointer, Rect,
    app::{App, Ctl, Event, Runtime, SurfaceId, Waker},
    theme::color,
};

use wayland_client::Proxy;

use super::{client::TestClient, harness::Harness};

#[derive(Default)]
struct Shadowed {
    surface: Option<SurfaceId>,
    waker: Option<Waker>,
    /// The last pointer position the surface was given (logical).
    pointer: Option<(f64, f64)>,
    configured: bool,
}

impl App for Shadowed {
    fn draw(&mut self, _surface: SurfaceId, canvas: &mut Canvas) {
        let (w, h) = canvas.size();
        canvas.fill(
            Rect::sized(w as i32, h as i32),
            color(sash_theme::Theme::DARK.chrome),
        );
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { .. } => self.configured = true,
            Event::Input {
                input: sash_ui::Input::Pointer(Pointer::Motion { x, y }),
                ..
            } => self.pointer = Some((x, y)),
            Event::Input {
                input: sash_ui::Input::Pointer(Pointer::Leave),
                ..
            } => self.pointer = None,
            // Tag 1: the region again, as the whole surface.
            Event::Woken { tag: 1 } => {
                ctl.set_input_region(self.surface.unwrap(), None);
            }
            _ => {}
        }
    }
}

fn pump(rt: &mut Runtime<Shadowed>, what: &str, done: impl Fn(&Shadowed) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(rt.app()) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5)))
            .expect("the app");
    }
}

#[test]
fn a_layer_surface_takes_the_pointer_only_in_its_input_region() {
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut window = TestClient::connect(&socket);
        let w = window.map_window();
        let mut rt = Runtime::connect(stream, Shadowed::default(), |a, ctl| {
            a.waker = Some(ctl.waker());
            let surface = ctl.create_layer(PanelSpec {
                namespace: "shadowed".into(),
                layer: Layer::Top,
                anchor: Edges {
                    top: true,
                    bottom: false,
                    left: true,
                    right: false,
                },
                size: (200, 200),
                margin: 0,
                margins: None,
                exclusive_zone: 0,
                keyboard: Keyboard::None,
                output: None,
            });
            // The card inside its shadow.
            ctl.set_input_region(surface, Some(vec![Rect::new(50, 50, 100, 100)]));
            a.surface = Some(surface);
        })
        .expect("the app");
        pump(&mut rt, "the surface", |a| a.configured);
        for _ in 0..20 {
            rt.dispatch(Some(Duration::from_millis(5)))
                .expect("the app");
            server.on_server(|h| h.step());
        }

        // Over the shadow: the window below.
        server.on_server(|h| h.pointer_to(30.0, 30.0));
        window.roundtrip();
        assert_eq!(
            window.events.pointer_focus,
            Some(w.surface.id()),
            "through the shadow"
        );
        // Over the card: the surface.
        server.on_server(|h| h.pointer_to(100.0, 120.0));
        pump(&mut rt, "the pointer on the card", |a| {
            a.pointer == Some((100.0, 120.0))
        });
        window.roundtrip();
        assert_eq!(window.events.pointer_focus, None, "the window left");
        // Out again over the shadow.
        server.on_server(|h| h.pointer_to(20.0, 180.0));
        pump(&mut rt, "the pointer gone", |a| a.pointer.is_none());

        // The whole surface again.
        rt.app().waker.as_ref().unwrap().wake(1);
        for _ in 0..20 {
            rt.dispatch(Some(Duration::from_millis(5)))
                .expect("the app");
            server.on_server(|h| h.step());
        }
        server.on_server(|h| h.pointer_to(30.0, 31.0));
        pump(&mut rt, "the pointer on the whole surface", |a| {
            a.pointer == Some((30.0, 31.0))
        });
    });
}
