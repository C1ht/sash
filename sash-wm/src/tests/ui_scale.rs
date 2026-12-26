// SPDX-License-Identifier: Apache-2.0

//! Scale S2 (owner, 2026-12-19): sash-ui's surfaces at the output's scale. A layer
//! surface, a window and a popup made through sash-ui's runtime take the fractional
//! scale sash-wm prefers: a buffer of round(logical x scale) pixels on each axis, the
//! viewport's destination at the logical size, no buffer scale; everything the app is
//! given stays logical. A live change of the output's scale draws them again at the new
//! one; back at 1 the buffer is the logical size again.

use std::time::{Duration, Instant};

use sash_ui::{
    Canvas, Edges, Keyboard, Layer, PanelSpec, Rect,
    app::{
        App, Ctl, Event, PopupSide, PopupSpec, Runtime, SurfaceId, Waker, WindowSpec, buffer_size,
    },
    theme::color,
};
use smithay::{
    backend::renderer::utils::with_renderer_surface_state,
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    wayland::{compositor::with_states, viewporter::ViewportCachedState},
};

use super::harness::{Harness, Remote};
use crate::{layout::WindowId, output::SCALES, trust::Role};

/// What the app saw: each surface's configured sizes (logical) and the canvases it was
/// given (buffer size and scale).
#[derive(Default)]
struct Seen {
    configured: Vec<(SurfaceId, (u32, u32))>,
    drawn: Vec<(SurfaceId, (u32, u32), f32)>,
}

/// A panel (and on request a popup on it) or a window, filled with one colour and a
/// one logical pixel line along its top.
struct Probe {
    window: bool,
    surface: Option<SurfaceId>,
    waker: Option<Waker>,
    seen: Seen,
}

impl Probe {
    fn new(window: bool) -> Self {
        Self {
            window,
            surface: None,
            waker: None,
            seen: Seen::default(),
        }
    }

    fn start(&mut self, ctl: &mut Ctl) {
        self.waker = Some(ctl.waker());
        self.surface = Some(if self.window {
            ctl.create_window(WindowSpec {
                title: "Probe".into(),
                app_id: "probe".into(),
                size: (343, 233),
                min_size: (144, 89),
                fills_bar: false,
            })
        } else {
            ctl.create_layer(PanelSpec {
                namespace: "probe".into(),
                layer: Layer::Top,
                anchor: Edges {
                    top: false,
                    bottom: true,
                    left: false,
                    right: false,
                },
                size: (343, 101),
                margin: 13,
                margins: None,
                exclusive_zone: 0,
                keyboard: Keyboard::None,
                output: None,
            })
        });
    }
}

impl App for Probe {
    fn draw(&mut self, surface: SurfaceId, canvas: &mut Canvas) {
        let (w, h) = canvas.size();
        self.seen.drawn.push((surface, (w, h), canvas.scale()));
        let theme = sash_theme::Theme::DARK;
        canvas.fill(Rect::sized(w as i32, h as i32), color(theme.chrome));
        let line = sash_ui::canvas::to_device(Rect::new(0, 0, 343, 1), canvas.scale());
        canvas.fill(line, color(theme.text));
    }

    /// A wake asks for a menu over the panel.
    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { surface, size } => self.seen.configured.push((surface, size)),
            // A press on the window starts a drag with a 72 x 72 picture at the scale.
            Event::Input {
                surface,
                input: sash_ui::Input::Pointer(sash_ui::Pointer::Press { .. }),
                ..
            } if self.window => {
                let scale = ctl.scale(surface);
                let (w, h) = buffer_size((72, 72), scale);
                let icon = sash_ui::app::DragIcon {
                    pixels: [0x40, 0x80, 0xc0, 0xff].repeat((w * h) as usize),
                    width: w,
                    height: h,
                    size: (72, 72),
                    scale,
                    hotspot: (36, 36),
                };
                let transfer = sash_ui::app::Transfer {
                    data: vec![("text/plain".into(), b"probe".to_vec())],
                };
                ctl.start_drag(surface, transfer, true, false, Some(icon));
            }
            Event::Woken { .. } => {
                if let Some(parent) = self.surface {
                    ctl.create_popup(PopupSpec {
                        parent,
                        anchor: Rect::new(100, 10, 1, 1),
                        side: PopupSide::Above,
                        gap: 8,
                        size: (233, 144),
                    });
                }
            }
            _ => {}
        }
    }
}

fn pump(rt: &mut Runtime<Probe>, what: &str, done: impl Fn(&mut Runtime<Probe>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("probe");
    }
}

fn settle(rt: &mut Runtime<Probe>) {
    for _ in 0..20 {
        rt.dispatch(Some(Duration::from_millis(5))).expect("probe");
    }
}

fn ask<T: Send + 'static>(
    server: &Remote,
    f: impl FnOnce(&mut Harness) -> T + Send + 'static,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| tx.send(f(h)).unwrap());
    rx.recv().unwrap()
}

/// What sash-wm holds for a surface: its committed buffer (pixels, at buffer scale 1),
/// its buffer scale and its viewport's destination.
#[derive(Debug, PartialEq, Eq)]
struct Committed {
    buffer: Option<(i32, i32)>,
    buffer_scale: i32,
    destination: Option<(i32, i32)>,
}

fn committed(surface: &WlSurface) -> Committed {
    let (buffer, buffer_scale) = with_renderer_surface_state(surface, |s| {
        (s.buffer_size().map(|b| (b.w, b.h)), s.buffer_scale())
    })
    .unwrap_or((None, 1));
    let destination = with_states(surface, |states| {
        states
            .cached_state
            .get::<ViewportCachedState>()
            .current()
            .dst
            .map(|d| (d.w, d.h))
    });
    Committed {
        buffer,
        buffer_scale,
        destination,
    }
}

fn layer_committed(server: &Remote) -> Committed {
    ask(server, |h| {
        let surfaces = h.server.state.layer_surfaces_shown();
        committed(surfaces.first().expect("the panel"))
    })
}

fn window_committed(server: &Remote) -> Committed {
    ask(server, |h| {
        let surface = h
            .server
            .state
            .windows
            .by_id(WindowId(1))
            .and_then(|m| m.window.toplevel().map(|t| t.wl_surface().clone()))
            .expect("the window");
        committed(&surface)
    })
}

/// The panel at every scale: its buffer is round(logical x scale), the viewport's
/// destination the logical size, the buffer scale 1; the app is told the logical size
/// and draws into a canvas of the buffer's size at the scale.
#[test]
fn a_panel_is_drawn_at_the_exact_scale() {
    for scale in SCALES {
        let mut harness = Harness::new();
        harness.server.state.set_output_scale(scale);
        let stream = harness.server.state.privileged_connection_for_tests();
        harness.run_with_remote(move |server| {
            let mut rt =
                Runtime::connect(stream, Probe::new(false), |a, ctl| a.start(ctl)).expect("probe");
            pump(&mut rt, "the panel", |rt| rt.size(1).is_some());
            settle(&mut rt);
            let want = buffer_size((343, 101), scale);
            assert_eq!(rt.size(1), Some((343, 101)), "x{scale}: logical");
            assert_eq!(rt.scale(1), scale, "x{scale}");
            assert_eq!(rt.buffer_size(1), Some(want), "x{scale}");
            assert_eq!(
                rt.last_pixels(1).map(|p| p.len()),
                Some((want.0 * want.1 * 4) as usize)
            );
            let seen = &rt.app().seen;
            assert!(seen.configured.iter().all(|(_, s)| *s == (343, 101)));
            let (_, size, s) = *seen.drawn.last().expect("drawn");
            assert_eq!((size, s), (want, scale as f32), "x{scale}");
            assert_eq!(
                layer_committed(&server),
                Committed {
                    buffer: Some((want.0 as i32, want.1 as i32)),
                    buffer_scale: 1,
                    destination: Some((343, 101)),
                },
                "x{scale}"
            );
        });
    }
}

/// The scale changes while the panel shows: it is configured again at the same
/// logical size and drawn at the new scale; back at 1, buffer and logical size agree.
#[test]
fn a_live_change_draws_the_panel_again_at_the_new_scale() {
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut rt =
            Runtime::connect(stream, Probe::new(false), |a, ctl| a.start(ctl)).expect("probe");
        pump(&mut rt, "the panel", |rt| rt.size(1).is_some());
        settle(&mut rt);
        assert_eq!(rt.buffer_size(1), Some((343, 101)));
        for scale in [1.25, 1.75, 2.0, 1.5, 1.0] {
            server.on_server(move |h| h.server.state.set_output_scale(scale));
            let want = buffer_size((343, 101), scale);
            pump(&mut rt, "the new scale", |rt| rt.scale(1) == scale);
            settle(&mut rt);
            assert_eq!(rt.size(1), Some((343, 101)), "x{scale}");
            assert_eq!(rt.buffer_size(1), Some(want), "x{scale}");
            let (_, size, s) = *rt.app().seen.drawn.last().expect("drawn");
            assert_eq!((size, s), (want, scale as f32), "x{scale}");
            let c = layer_committed(&server);
            assert_eq!(c.buffer, Some((want.0 as i32, want.1 as i32)), "x{scale}");
            assert_eq!(c.buffer_scale, 1);
            assert_eq!(c.destination, Some((343, 101)));
        }
    });
}

/// The memory follows the size (optimisation pass, 2026-12-20): after the panel was
/// drawn at 2 and is drawn at 1 again, it holds memory for its size at 1 (one pool for
/// the whole process kept its largest size for good).
#[test]
fn the_panels_memory_follows_its_size() {
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut rt =
            Runtime::connect(stream, Probe::new(false), |a, ctl| a.start(ctl)).expect("probe");
        pump(&mut rt, "the panel", |rt| rt.size(1).is_some());
        settle(&mut rt);
        let at_one = rt.pool_bytes();
        let buffer = 343 * 101 * 4;
        assert!(at_one >= buffer, "a buffer's room: {at_one}");
        server.on_server(|h| h.server.state.set_output_scale(2.0));
        pump(&mut rt, "scale 2", |rt| rt.scale(1) == 2.0);
        settle(&mut rt);
        let at_two = rt.pool_bytes();
        assert!(at_two >= 4 * buffer, "room for the larger buffer: {at_two}");
        server.on_server(|h| h.server.state.set_output_scale(1.0));
        pump(&mut rt, "scale 1", |rt| rt.scale(1) == 1.0);
        settle(&mut rt);
        let again = rt.pool_bytes();
        println!("pool bytes: at 1 {at_one}, at 2 {at_two}, at 1 again {again}");
        assert!(
            again <= 4 * buffer && again < at_two,
            "back at 1 it holds {again} bytes (at 2: {at_two})"
        );
    });
}

/// A window (Files' and Settings' kind) at 1.25 and 1.75, then a popup on the panel:
/// both at the exact scale with logical sizes for the app.
#[test]
fn a_window_and_a_popup_take_the_scale_too() {
    for scale in [1.25, 1.75] {
        let mut harness = Harness::new();
        harness.server.state.set_layout_area((1600, 1000).into());
        harness.server.state.set_output_scale(scale);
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
                    .set_new_mode(crate::layout::Mode::Floating)
            });
            let mut rt =
                Runtime::connect(stream, Probe::new(true), |a, ctl| a.start(ctl)).expect("probe");
            pump(&mut rt, "the window", |rt| rt.size(1).is_some());
            settle(&mut rt);
            let logical = rt.size(1).expect("configured");
            let want = buffer_size(logical, scale);
            assert_eq!(rt.buffer_size(1), Some(want), "x{scale}");
            let c = window_committed(&server);
            assert_eq!(c.buffer, Some((want.0 as i32, want.1 as i32)), "x{scale}");
            assert_eq!(c.buffer_scale, 1);
            assert_eq!(
                c.destination,
                Some((logical.0 as i32, logical.1 as i32)),
                "x{scale}"
            );
        });
    }
    // A popup (a menu) on the shell's panel.
    let mut harness = Harness::new();
    harness.server.state.set_output_scale(1.75);
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |server| {
        let mut rt =
            Runtime::connect(stream, Probe::new(false), |a, ctl| a.start(ctl)).expect("probe");
        pump(&mut rt, "the panel", |rt| rt.size(1).is_some());
        settle(&mut rt);
        rt.app().waker.as_ref().expect("waker").wake(1);
        pump(&mut rt, "the popup", |rt| rt.size(2).is_some());
        settle(&mut rt);
        assert_eq!(rt.size(2), Some((233, 144)));
        assert_eq!(rt.buffer_size(2), Some(buffer_size((233, 144), 1.75)));
        assert_eq!(rt.buffer_size(2), Some((408, 252)));
        // A live change resizes the logical output: the menu (not reactive) is dismissed
        // as on any output resize (M7); the panel is drawn again at 1.25, and a popup
        // opened after it is at 1.25.
        server.on_server(|h| h.server.state.set_output_scale(1.25));
        pump(&mut rt, "the panel's new scale", |rt| rt.scale(1) == 1.25);
        pump(&mut rt, "the menu dismissed", |rt| rt.size(2).is_none());
        settle(&mut rt);
        assert_eq!(rt.buffer_size(1), Some(buffer_size((343, 101), 1.25)));
        rt.app().waker.as_ref().expect("waker").wake(1);
        pump(&mut rt, "the popup again", |rt| rt.size(3).is_some());
        settle(&mut rt);
        assert_eq!(rt.buffer_size(3), Some(buffer_size((233, 144), 1.25)));
    });
}

/// A tiled window across live changes (the Scale setting, S3): it is configured again
/// to its tile on the new logical output, drawn at the new scale, and its tile stays
/// inside the logical output at every scale.
#[test]
fn a_tiled_window_follows_a_live_change() {
    let mut harness = Harness::new();
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Calculator);
    harness.run_with_remote(move |server| {
        let mut rt =
            Runtime::connect(stream, Probe::new(true), |a, ctl| a.start(ctl)).expect("probe");
        pump(&mut rt, "the window", |rt| rt.size(1).is_some());
        settle(&mut rt);
        for scale in [1.5, 1.75, 1.25, 2.0, 1.0] {
            let output = ask(&server, move |h| {
                h.server.state.set_output_scale(scale);
                let o = h.server.state.output().cloned().unwrap();
                crate::output::logical_size(&o)
            });
            pump(&mut rt, "the new scale", |rt| rt.scale(1) == scale);
            settle(&mut rt);
            let logical = rt.size(1).expect("configured");
            // The tile: inside the logical output (the harness's gaps and frame aside).
            assert!(
                logical.0 as i32 <= output.w && logical.1 as i32 <= output.h,
                "x{scale}: {logical:?} in {output:?}"
            );
            assert!(
                logical.0 as i32 >= output.w - 26 - 34 - 2,
                "x{scale}: the tile follows the output ({logical:?} in {output:?})"
            );
            let want = buffer_size(logical, scale);
            assert_eq!(rt.buffer_size(1), Some(want), "x{scale}");
            let c = window_committed(&server);
            assert_eq!(c.buffer, Some((want.0 as i32, want.1 as i32)), "x{scale}");
            assert_eq!(
                c.destination,
                Some((logical.0 as i32, logical.1 as i32)),
                "x{scale}"
            );
        }
    });
}

/// Every layer surface and the lock surface sash-wm holds: its committed buffer is
/// round(destination x scale) with the viewport's destination set and buffer scale 1.
fn shell_surfaces_exact(server: &Remote, scale: f64, what: &str) -> usize {
    let all = ask(server, |h| {
        let state = &h.server.state;
        let mut surfaces = state.layer_surfaces_shown();
        surfaces.extend(
            state
                .session_lock
                .surfaces
                .iter()
                .map(|l| l.surface.clone()),
        );
        surfaces.iter().map(committed).collect::<Vec<_>>()
    });
    for c in &all {
        let dst = c.destination.expect("a viewport destination");
        let want = buffer_size((dst.0 as u32, dst.1 as u32), scale);
        assert_eq!(
            (c.buffer, c.buffer_scale),
            (Some((want.0 as i32, want.1 as i32)), 1),
            "{what} x{scale}: {c:?}"
        );
    }
    all.len()
}

/// The real shell (Scale S2 and S3): started at 1.75 with a PNG wallpaper, then changed
/// live to 1.25 and locked. The wallpaper, the dock and the lock surface are all at the
/// exact scale; the wallpaper is drawn from the picture over the whole buffer (the
/// picture is made at the buffer's size, not the logical one), at both scales.
#[test]
fn the_shell_follows_the_scale() {
    use sash_shell::{apps::Apps, shell::Shell};
    let dir = std::env::temp_dir().join(format!("sash-ui-scale-shell-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let png = dir.join("wall.png");
    {
        let file = std::fs::File::create(&png).unwrap();
        let mut enc = png::Encoder::new(std::io::BufWriter::new(file), 4, 2);
        enc.set_color(png::ColorType::Rgba);
        enc.set_depth(png::BitDepth::Eight);
        enc.write_header()
            .unwrap()
            .write_image_data(&[0x40, 0x80, 0xc0, 0xff].repeat(8))
            .unwrap();
    }
    let path = png.to_string_lossy().into_owned();
    let mut harness = Harness::new();
    harness.server.state.set_output_scale(1.75);
    let stream = harness.server.state.privileged_connection_for_tests();
    let settings = harness
        .server
        .state
        .privileged_connection_for_tests_as(Role::Settings);
    harness.run_with_remote(move |server| {
        let shell = Shell::new(Apps::from_entries(Vec::new()), None);
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        let deadline = Instant::now() + Duration::from_secs(10);
        let pump =
            |rt: &mut Runtime<Shell>, what: &str, done: &dyn Fn(&mut Runtime<Shell>) -> bool| {
                while !done(rt) {
                    assert!(Instant::now() < deadline, "timed out waiting for {what}");
                    rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
                }
            };
        pump(&mut rt, "the dock", &|rt| rt.size(2).is_some());
        let mut app = super::client::TestClient::from_connection(
            wayland_client::Connection::from_socket(settings).expect("connection"),
        );
        let object = app
            .events
            .settings
            .object
            .clone()
            .expect("sash_settings_v1");
        object.set("wallpaper".into(), path.clone());
        app.roundtrip();
        pump(&mut rt, "the wallpaper", &|rt| rt.app().wallpaper_loaded());
        // The wallpaper's surface is the first: the picture fills its whole buffer.
        let wallpaper_filled = |rt: &mut Runtime<Shell>, scale: f64| {
            for _ in 0..20 {
                rt.dispatch(Some(Duration::from_millis(5))).expect("shell");
            }
            let logical = rt.size(1).expect("the wallpaper's surface");
            let (w, h) = buffer_size(logical, scale);
            assert_eq!(rt.buffer_size(1), Some((w, h)), "x{scale}");
            let pixels = rt.last_pixels(1).expect("drawn");
            let at = |x: u32, y: u32| {
                let i = ((y * w + x) * 4) as usize;
                pixels[i..i + 4].to_vec()
            };
            // The top right and bottom right corners (no desktop items, no dock there).
            let corner = at(w - 1, 0);
            assert_eq!(corner[3], 255, "x{scale}: opaque");
            assert_eq!(
                at(w - 1, h - 1),
                corner,
                "x{scale}: the picture reaches the corner"
            );
            assert_eq!(at(w - 1, h / 2), corner, "x{scale}");
        };
        wallpaper_filled(&mut rt, 1.75);
        assert!(shell_surfaces_exact(&server, 1.75, "started") >= 2);

        // A live change through the setting (S3): the shell draws again at 1.25.
        object.set("monitor.headless.scale".into(), "1.25".into());
        app.roundtrip();
        pump(&mut rt, "the new scale", &|rt| {
            rt.scale(1) == 1.25 && rt.scale(2) == 1.25
        });
        wallpaper_filled(&mut rt, 1.25);
        assert!(shell_surfaces_exact(&server, 1.25, "after the change") >= 2);

        // Locked: the lock surface at the exact scale too.
        server.on_server(|h| h.chord(&[super::harness::keys::ALT, super::harness::keys::L]));
        pump(&mut rt, "locked", &|rt| {
            rt.app().lock_phase() == sash_shell::shell::LockPhase::Locked
        });
        let has_lock = ask(&server, |h| h.server.state.session_lock.has_surface());
        assert!(has_lock, "the lock surface");
        // Nothing is presented here, so `locked` can come before the lock surface's first
        // picture: wait for that picture.
        pump(&mut rt, "the lock screen's first picture", &|_| {
            ask(&server, |h| {
                let surfaces = &h.server.state.session_lock.surfaces;
                surfaces
                    .iter()
                    .all(|l| committed(&l.surface).buffer.is_some())
            })
        });
        shell_surfaces_exact(&server, 1.25, "locked");
        object.set("monitor.trial".into(), "revert".into());
        app.roundtrip();
    });
    let _ = std::fs::remove_dir_all(&dir);
}

/// A drag picture at 1.75 (Scale S2): a buffer of round(72 x 1.75) = 126 pixels a side
/// with a viewport at 72 x 72 logical and buffer scale 1; at 2 the whole-scale path
/// (144 pixels at buffer scale 2, no viewport).
#[test]
fn a_drag_picture_takes_the_scale() {
    // Smithay reports a buffer's size divided by its buffer scale: 144 px at 2 is 72.
    for (scale, buffer, buffer_scale, destination) in [
        (1.75, (126, 126), 1, Some((72, 72))),
        (2.0, (72, 72), 2, None),
    ] {
        let mut harness = Harness::new();
        harness.server.state.set_layout_area((1600, 1000).into());
        harness.server.state.set_output_scale(scale);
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
                    .set_new_mode(crate::layout::Mode::Floating)
            });
            let mut rt =
                Runtime::connect(stream, Probe::new(true), |a, ctl| a.start(ctl)).expect("probe");
            pump(&mut rt, "the window", |rt| rt.size(1).is_some());
            settle(&mut rt);
            // The middle of the window.
            let middle = ask(&server, |h| {
                let r = h
                    .server
                    .state
                    .windows
                    .layout
                    .rect_of(WindowId(1))
                    .expect("placed");
                (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2))
            });
            server.on_server(move |h| {
                h.pointer_to(middle.0, middle.1);
                h.button(
                    crate::seat::BTN_LEFT,
                    smithay::backend::input::ButtonState::Pressed,
                );
            });
            settle(&mut rt);
            let c = ask(&server, |h| {
                h.server.state.drag_icon().map(|(icon, _)| committed(&icon))
            })
            .expect("a drag picture");
            assert_eq!(buffer_size((72, 72), 1.75), (126, 126));
            assert_eq!(
                c,
                Committed {
                    buffer: Some(buffer),
                    buffer_scale,
                    destination,
                },
                "x{scale}"
            );
            server.on_server(|h| {
                h.button(
                    crate::seat::BTN_LEFT,
                    smithay::backend::input::ButtonState::Released,
                )
            });
            settle(&mut rt);
        });
    }
}

/// A panel painted in bands: each wake paints the next band and marks only it.
struct Bands {
    surface: Option<SurfaceId>,
    waker: Option<Waker>,
    bands: u32,
}

impl App for Bands {
    fn draw(&mut self, _surface: SurfaceId, canvas: &mut Canvas) {
        let theme = sash_theme::Theme::DARK;
        let (w, h) = canvas.size();
        canvas.fill(Rect::sized(w as i32, h as i32), color(theme.chrome));
        for band in 0..self.bands {
            canvas.fill(
                Rect::new(band as i32 * 8, 0, 8, h as i32),
                color(theme.text),
            );
        }
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        if let (Event::Woken { .. }, Some(surface)) = (event, self.surface) {
            ctl.damage(surface, Rect::new(self.bands as i32 * 8, 0, 8, 101));
            self.bands += 1;
        }
    }
}

/// RAM pass (2026-12-20): an idle surface gives back the memory of the buffers the
/// compositor does not hold, and what it draws next is exactly what it would have drawn
/// (a given-back buffer is drawn whole, not only where the change was).
#[test]
fn idle_buffers_are_given_back_and_drawn_whole_again() {
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |_server| {
        let app = Bands {
            surface: None,
            waker: None,
            bands: 0,
        };
        let mut rt = Runtime::connect(stream, app, |a, ctl| {
            a.waker = Some(ctl.waker());
            a.surface = Some(ctl.create_layer(PanelSpec {
                namespace: "bands".into(),
                layer: Layer::Top,
                anchor: Edges {
                    top: false,
                    bottom: true,
                    left: false,
                    right: false,
                },
                size: (512, 101),
                margin: 13,
                margins: None,
                exclusive_zone: 0,
                keyboard: Keyboard::None,
                output: None,
            }));
        })
        .expect("bands");
        pump_bands(&mut rt, "the panel", |rt| rt.last_pixels(1).is_some());
        // Changes in quick succession: the compositor holds one buffer while the next
        // is drawn, so the surface has two.
        let wake = |rt: &mut Runtime<Bands>, bands: u32| {
            rt.app().waker.as_ref().unwrap().wake(0);
            pump_bands(rt, "the band", |rt| {
                rt.last_pixels(1).is_some_and(|p| {
                    // The band's first pixel is the text colour, not the chrome.
                    let x = (bands - 1) as usize * 8;
                    p[x * 4..x * 4 + 4] != p[511 * 4..512 * 4]
                })
            });
        };
        for bands in 1..=4 {
            wake(&mut rt, bands);
        }
        for _ in 0..20 {
            rt.dispatch(Some(Duration::from_millis(5))).expect("bands");
        }
        assert_eq!(rt.buffer_size(1), Some((512, 101)));
        let buffer = 512 * 101 * 4;
        let before = rt.pool_resident_bytes();
        let freed = rt.trim_now();
        let after = rt.pool_resident_bytes();
        eprintln!("resident {before} bytes, {freed} given back, {after} after");
        assert!(before >= 2 * buffer - 8192, "two buffers drawn: {before}");
        assert!(freed >= buffer - 8192, "{freed}");
        assert!(after + buffer - 8192 <= before, "{after}");
        // Each following change marks one band only; the pictures are whole.
        for bands in 5..=8 {
            wake(&mut rt, bands);
            let pixels = rt.last_pixels(1).expect("drawn");
            let mut want = Bands {
                surface: None,
                waker: None,
                bands,
            };
            let mut reference = vec![0u8; pixels.len()];
            let mut canvas =
                Canvas::new(&mut reference, 512, 101, Rect::sized(512, 101)).expect("canvas");
            canvas.clear();
            want.draw(1, &mut canvas);
            assert!(pixels == reference, "{bands} bands: the picture is whole");
        }
    });
}

fn pump_bands(rt: &mut Runtime<Bands>, what: &str, done: impl Fn(&mut Runtime<Bands>) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while !done(rt) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("bands");
    }
}
