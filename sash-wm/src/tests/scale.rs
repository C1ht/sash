// SPDX-License-Identifier: Apache-2.0

//! Scale S1 (owner, 2026-12-17): the output at 1, 1.25, 1.5, 1.75 and 2. The layout's
//! logical output, what clients are told (fractional-scale, wl_output.scale), hit-testing
//! and resize zones in logical pixels, and (with a GPU) client buffers that fill their
//! frame with no seam and viewport crops masked like whole buffers.

use smithay::utils::{Logical, Point};

use super::{
    client::{TestClient, TestWindow},
    harness::{
        Harness, Remote,
        keys::{ALT, F},
    },
};
use crate::{
    layout::{
        Edges, Rect, WindowId,
        decor::{BAR, Button, Part},
        gaps::logical_output_size,
    },
    output::SCALES,
};

fn ask<T: Send + 'static>(
    server: &Remote,
    f: impl FnOnce(&mut Harness) -> T + Send + 'static,
) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| tx.send(f(h)).unwrap());
    rx.recv().unwrap()
}

/// A harness whose 800 x 600 output is at `scale`.
fn at_scale(scale: f64) -> Harness {
    let mut harness = Harness::new();
    harness.server.state.set_output_scale(scale);
    harness
}

/// A decorated window, floated at `rect` (logical), its buffer at the new size.
fn floating_window(client: &mut TestClient, server: &Remote, rect: Rect) -> TestWindow {
    let window = client.create_window_without_commit();
    std::mem::forget(client.decorate(&window, None));
    window.surface.commit();
    client.dispatch_until("configure", |e| e.configures >= 1);
    client.ack_and_commit(&window);
    server.on_server(move |h| {
        h.chord(&[ALT, F]);
        let state = &mut h.server.state;
        state.windows.layout.set_floating_rect(WindowId(1), rect);
        state.arrange();
    });
    client.roundtrip();
    client.ack_and_commit(&window);
    window
}

/// The layout's logical output is round(physical / scale); the pointer stays inside it.
#[test]
fn the_layout_is_on_the_logical_output_at_every_scale() {
    for scale in SCALES {
        let mut harness = at_scale(scale);
        let want = logical_output_size((800, 600), scale);
        let output = harness.server.state.windows.layout.output();
        assert_eq!((output.w, output.h), want, "x{scale}");
        // A relative motion far past the corner stops on the last logical pixel.
        harness
            .server
            .state
            .pointer_moved_by((10_000.0, 10_000.0).into(), 0);
        let at = harness
            .server
            .state
            .seat
            .get_pointer()
            .unwrap()
            .current_location();
        assert_eq!(
            (at.x, at.y),
            (f64::from(want.0) - 1.0, f64::from(want.1) - 1.0),
            "x{scale}"
        );
    }
    // 800 x 600 at 1.5 is 533 x 400; at 1.75, 457 x 343.
    assert_eq!(logical_output_size((800, 600), 1.5), (533, 400));
    assert_eq!(logical_output_size((800, 600), 1.75), (457, 343));
}

/// A client that knows only integer scales gets wl_output.scale 2 at 1.5 (the ceiling)
/// and its window is laid out in logical pixels; a client with fractional-scale gets
/// 180 (1.5 in 120ths), and a new scale reaches the surfaces already there.
#[test]
fn a_client_without_fractional_scale_gets_scale_2_at_1_5() {
    let mut harness = at_scale(1.5);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut client = TestClient::connect(&socket);
        let _output = client.bind_output_v2();
        assert_eq!(client.events.hints.output_scale, Some(2));
        let window = client.map_window();
        let scale = client.fractional_scale(&window);
        assert_eq!(client.preferred_scale(&scale), Some(180));
        // The tile is the whole logical output, 533 x 400 (no gaps in the harness),
        // minus the 1 px outline on each side.
        let size = client.config(&window).map(|c| c.size);
        assert_eq!(size, Some((531, 398)));
        server.on_server(|h| h.server.state.set_output_scale(1.25));
        client.roundtrip();
        assert_eq!(client.preferred_scale(&scale), Some(150));
        assert_eq!(client.events.hints.output_scale, Some(2));
        server.on_server(|h| h.server.state.set_output_scale(1.0));
        client.roundtrip();
        assert_eq!(client.preferred_scale(&scale), Some(120));
        assert_eq!(client.events.hints.output_scale, Some(1));
    });
}

/// Hit-testing and resize zones are logical: the same logical points give the same
/// parts at every scale (buttons, the bar, the edge and corner zones, the client).
#[test]
fn hit_testing_and_resize_zones_are_the_same_at_every_scale() {
    for scale in SCALES {
        let mut harness = at_scale(scale);
        let socket = harness.socket_path();
        let rect = Rect::new(60, 50, 300, 200);
        let parts = harness.run_with_remote(move |server| {
            let mut client = TestClient::connect(&socket);
            let _window = floating_window(&mut client, &server, rect);
            ask(&server, move |h| {
                let state = &h.server.state;
                let at = |x: i32, y: i32| {
                    state
                        .decoration_at(Point::<f64, Logical>::from((
                            f64::from(x) + 0.5,
                            f64::from(y) + 0.5,
                        )))
                        .map(|(_, part)| part)
                };
                vec![
                    at(rect.x + 10, rect.y + 17),
                    at(rect.x + rect.w / 2, rect.y + 17),
                    at(rect.x + 2, rect.y + 120),
                    at(rect.right() - 2, rect.y + 120),
                    at(rect.x + rect.w / 2, rect.bottom() - 2),
                    at(rect.right() - 3, rect.bottom() - 3),
                    at(rect.x + rect.w / 2, rect.y + BAR + 40),
                ]
            })
        });
        let edges = |left, top, right, bottom| Edges {
            left,
            top,
            right,
            bottom,
        };
        assert_eq!(
            parts,
            vec![
                Some(Part::Button(Button::Close)),
                Some(Part::Bar),
                Some(Part::Resize(edges(true, false, false, false))),
                Some(Part::Resize(edges(false, false, true, false))),
                Some(Part::Resize(edges(false, false, false, true))),
                Some(Part::Resize(edges(false, false, true, true))),
                None,
            ],
            "x{scale}"
        );
    }
}

/// Where Smithay draws a client `w` logical pixels wide from physical `at`.
fn smithay_width(at: i32, w: i32, scale: f64) -> i32 {
    (f64::from(at) + f64::from(w) * scale).round() as i32 - at
}

/// A tile's client area in physical pixels (its cell's edges and its gaps rounded each on
/// its own) against the size Smithay draws the client's buffer at: for every gap size,
/// scale and common screen width, in halves, quarters and eighths of the usable area,
/// with and without a dock at the side, the two are within what `fill_scale` stretches.
/// A larger difference would leave a seam beside the client.
#[test]
fn a_gapped_windows_buffer_is_within_the_fill_slack() {
    use crate::layout::{
        decor::Decoration,
        gaps::{Frame, Gaps, Px},
    };

    /// A dock at the side with its gap to the screen's edge.
    const SIDE_DOCK: i32 = 94;
    for gaps in sash_theme::WindowGaps::ALL.map(Gaps::of) {
        let mut largest = (0, String::new());
        for scale in SCALES {
            for physical in [5120, 3440, 2560, 1920, 1440, 1080] {
                let size = (physical, 1440);
                let logical = logical_output_size(size, scale);
                let px = Px::pinned(scale, logical, size);
                for dock in [0, SIDE_DOCK] {
                    let usable = Rect::new(dock, 0, logical.0 - dock, logical.1);
                    for parts in [1, 2, 4, 8] {
                        for part in 0..parts {
                            let edge = |n: i32| usable.x + usable.w * n / parts;
                            let cell =
                                Rect::new(edge(part), 0, edge(part + 1) - edge(part), usable.h);
                            let frame = Frame::gapped(cell, usable, gaps, px);
                            let inner_rect = Decoration::FULL.inner(frame.logical);
                            let clip = frame.map(inner_rect);
                            let drawn = smithay_width(clip.loc.x, inner_rect.w, scale);
                            let off = (drawn - clip.size.w).abs();
                            if off > largest.0 {
                                largest = (
                                    off,
                                    format!(
                                        "{gaps:?} x{scale}, {physical} px wide, dock {dock}, \
                                         part {part} of {parts}"
                                    ),
                                );
                            }
                        }
                    }
                }
            }
        }
        println!("largest difference: {} px ({})", largest.0, largest.1);
        assert!(
            largest.0 <= crate::render::FILL_SLACK,
            "{} px off: {}",
            largest.0,
            largest.1
        );
    }
}

/// The GPU tests below: the output (800 x 600 physical) drawn by the real path.
#[cfg(debug_assertions)]
mod gpu {
    use smithay::backend::{
        egl::{EGLContext, EGLDevice, EGLDisplay},
        renderer::gles::GlesRenderer,
    };

    use super::*;

    const GREEN: u32 = 0xff_00_ff_00;
    const RED: u32 = 0xff_ff_00_00;

    fn renderer() -> GlesRenderer {
        let device = EGLDevice::enumerate()
            .expect("EGL device enumeration")
            .find(|d| d.render_device_path().is_ok())
            .expect("a GPU render node");
        // Safety: the display and context live as long as the renderer that owns them.
        let display = unsafe { EGLDisplay::new(device) }.expect("EGL display");
        let context = EGLContext::new(&display).expect("EGL context");
        unsafe { GlesRenderer::new(context) }.expect("GLES renderer")
    }

    /// The output as the backends draw it: RGBA rows, 800 px wide.
    fn frame(harness: &Harness, renderer: &mut GlesRenderer) -> Vec<u8> {
        crate::capture::render_rgba(renderer, &harness.server.state, (800, 600).into())
            .expect("render")
    }

    fn pixel(pixels: &[u8], x: i32, y: i32) -> [u8; 3] {
        let i = (y as usize * 800 + x as usize) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    }

    /// At 1.25, 1.5 and 1.75 a floating window placed where its client's buffer is
    /// drawn a pixel narrower or shorter than the frame's client rectangle: the buffer
    /// fills the rectangle (no seam beside the outline), and nothing of it is outside.
    #[test]
    #[ignore = "needs a GPU"]
    fn gpu_a_buffer_a_pixel_off_its_frame_draws_with_no_seam() {
        let mut renderer = renderer();
        for scale in [1.25, 1.5, 1.75] {
            let mut harness = at_scale(scale);
            harness
                .server
                .state
                .windows
                .layout
                .set_radius(crate::layout::shape::RADIUS);
            // A window whose client area Smithay draws a pixel or two off the frame's
            // client rectangle on both axes (as the output places it), short where the
            // scale has such places.
            let output_px = harness.server.state.px(scale);
            let decoration = crate::layout::decor::Decoration::FULL;
            let diff = |rect: Rect| {
                let clip =
                    crate::layout::gaps::Frame::plain(rect, output_px).map(decoration.inner(rect));
                let inner = decoration.inner(rect);
                (
                    smithay_width(clip.loc.x, inner.w, scale) - clip.size.w,
                    smithay_width(clip.loc.y, inner.h, scale) - clip.size.h,
                )
            };
            let cases =
                || (40..80).flat_map(|x| (300..340).map(move |w| Rect::new(x, x - 3, w, w - 100)));
            let rect = cases()
                .find(|&r| diff(r).0 < 0 && diff(r).1 < 0)
                .or_else(|| cases().find(|&r| diff(r).0 != 0 && diff(r).1 != 0))
                .expect("a client rectangle off its frame");
            println!("x{scale}: drawn minus frame {:?}", diff(rect));
            let socket = harness.socket_path();
            harness.run_with_remote(move |server| {
                let mut client = TestClient::connect(&socket);
                let mut window = client.create_window_without_commit();
                window.color = GREEN;
                std::mem::forget(client.decorate(&window, None));
                window.surface.commit();
                client.dispatch_until("configure", |e| e.configures >= 1);
                client.ack_and_commit(&window);
                server.on_server(move |h| {
                    h.chord(&[ALT, F]);
                    let state = &mut h.server.state;
                    state.windows.layout.set_floating_rect(WindowId(1), rect);
                    state.arrange();
                    h.pointer_to(5.0, 5.0);
                });
                client.roundtrip();
                client.ack_and_commit(&window);
                std::mem::forget((client, window));
            });
            for _ in 0..10 {
                harness.step();
            }
            let state = &harness.server.state;
            let inner = decoration.inner(rect);
            let clip = state
                .windows
                .layout
                .frame(WindowId(1), state.px(scale))
                .expect("frame")
                .map(inner);
            let pixels = frame(&harness, &mut renderer);
            let green = [0, 255, 0];
            let (x0, x1) = (clip.loc.x, clip.loc.x + clip.size.w);
            let (y0, y1) = (clip.loc.y, clip.loc.y + clip.size.h);
            let (my, mx) = ((y0 + y1) / 2, (x0 + x1) / 2);
            for xx in x0..x1 {
                assert_eq!(pixel(&pixels, xx, my), green, "x{scale}: column {xx}");
            }
            for yy in y0..y1 {
                assert_eq!(pixel(&pixels, mx, yy), green, "x{scale}: row {yy}");
            }
            for (xx, yy) in [(x0 - 1, my), (x1, my), (mx, y1)] {
                assert_ne!(pixel(&pixels, xx, yy), green, "x{scale}: {xx},{yy} outside");
            }
            println!(
                "x{scale}: window {rect:?}, client rectangle {clip:?}, \
                 drawn by Smithay {} x {}",
                smithay_width(x0, inner.w, scale),
                smithay_width(y0, inner.h, scale)
            );
        }
    }

    /// A client that shows a part of a larger buffer through wp_viewporter (red on the
    /// left, green from the crop on, the crop ending before the buffer's edge) is drawn exactly like one that
    /// commits the green half alone: the rounded mask follows the crop, at 1 and 1.5.
    #[test]
    #[ignore = "needs a GPU"]
    fn gpu_a_viewport_crop_is_masked_like_a_whole_buffer() {
        let mut renderer = renderer();
        for scale in [1.0, 1.5] {
            let mut frames = Vec::new();
            for cropped in [false, true] {
                let rect = Rect::new(60, 50, 300, 220);
                let mut harness = at_scale(scale);
                harness
                    .server
                    .state
                    .windows
                    .layout
                    .set_radius(crate::layout::shape::RADIUS);
                let socket = harness.socket_path();
                harness.run_with_remote(move |server| {
                    let mut client = TestClient::connect(&socket);
                    let mut window = client.create_window_without_commit();
                    window.color = GREEN;
                    std::mem::forget(client.decorate(&window, None));
                    window.surface.commit();
                    client.dispatch_until("configure", |e| e.configures >= 1);
                    client.ack_and_commit(&window);
                    server.on_server(move |h| {
                        h.chord(&[ALT, F]);
                        let state = &mut h.server.state;
                        state.windows.layout.set_floating_rect(WindowId(1), rect);
                        state.arrange();
                        h.pointer_to(5.0, 5.0);
                    });
                    client.roundtrip();
                    if cropped {
                        let (w, h) = client.config(&window).expect("configure").size;
                        let serial =
                            client.events.serials[&wayland_client::Proxy::id(&window.xdg_surface)];
                        window.xdg_surface.ack_configure(serial);
                        let viewport = client.viewport(&window.surface);
                        // Red ends 8 columns before the crop: the texture filter at
                        // the crop's edge reads only green (it samples past a source
                        // crop's edge when the crop is scaled).
                        // The crop ends 20 columns before the buffer's edge.
                        let buffer = client.buffer_split((2 * w + 20, h), w - 8, RED, GREEN);
                        viewport.set_source(f64::from(w), 0.0, f64::from(w), f64::from(h));
                        viewport.set_destination(w, h);
                        window.surface.attach(Some(&buffer), 0, 0);
                        window.surface.damage_buffer(0, 0, 2 * w + 20, h);
                        window.surface.commit();
                        client.roundtrip();
                        std::mem::forget(viewport);
                    } else {
                        client.ack_and_commit(&window);
                    }
                    std::mem::forget((client, window));
                });
                for _ in 0..10 {
                    harness.step();
                }
                let p = {
                    let state = &harness.server.state;
                    state
                        .windows
                        .layout
                        .frame(WindowId(1), state.px(scale))
                        .expect("frame")
                        .physical
                };
                frames.push((p, frame(&harness, &mut renderer)));
            }
            let (p, whole) = &frames[0];
            let (_, crop) = &frames[1];
            let mut worst = 0;
            for y in p.loc.y - 2..p.loc.y + p.size.h + 2 {
                for x in p.loc.x - 2..p.loc.x + p.size.w + 2 {
                    let (a, b) = (pixel(whole, x, y), pixel(crop, x, y));
                    let diff = (0..3).map(|k| a[k].abs_diff(b[k])).max().unwrap_or(0);
                    worst = worst.max(diff);
                    assert!(diff <= 2, "x{scale}: {x},{y}: whole {a:?}, cropped {b:?}");
                    assert_ne!(b, [255, 0, 0], "x{scale}: the cropped-away half shows");
                }
            }
            // The cut-off corner shows what is behind the window.
            let corner = (p.loc.x + p.size.w - 1, p.loc.y + p.size.h - 1);
            assert_ne!(pixel(crop, corner.0, corner.1), [0, 255, 0], "x{scale}");
            println!("x{scale}: cropped against whole, worst difference {worst}");
        }
    }
}
