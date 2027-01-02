// SPDX-License-Identifier: Apache-2.0

//! Tests that render with a real GPU (headless: an EGL device, no window, never the
//! host screen). Ignored by default; run with
//! `SASH_CAPTURE_DIR=<dir> cargo test -p sash-wm -- --ignored --nocapture gpu`.

use std::time::{Duration, Instant};

use smithay::{
    backend::input::{ButtonState, KeyState},
    backend::{
        allocator::Fourcc,
        egl::{EGLContext, EGLDevice, EGLDisplay},
        renderer::{
            Bind, Offscreen,
            damage::OutputDamageTracker,
            gles::{GlesRenderer, GlesTexture},
        },
    },
    utils::{Size, Transform},
};

use super::{
    client::TestClient,
    harness::{
        Harness,
        keys::{ALT, F},
    },
};
use crate::{render, seat::BTN_LEFT};

const COLORS: [u32; 3] = [0xff_c0_39_2b, 0xff_27_ae_60, 0xff_8e_44_ad];

pub(super) fn renderer() -> GlesRenderer {
    let device = EGLDevice::enumerate()
        .expect("EGL device enumeration")
        .find(|d| d.render_device_path().is_ok())
        .expect("a GPU render node");
    // Safety: the display and context live as long as the renderer that owns them.
    let display = unsafe { EGLDisplay::new(device) }.expect("EGL display");
    let context = EGLContext::new(&display).expect("EGL context");
    unsafe { GlesRenderer::new(context) }.expect("GLES renderer")
}

/// Three coloured windows, 1 | (2 / 3); window 3 floats and is being dragged with its
/// pointer in the left zone (button still held), so the snap preview shows.
fn drag_into_left_zone(harness: &mut Harness) {
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut clients = Vec::new();
        for color in COLORS {
            let mut c = TestClient::connect(&socket);
            let mut w = c.create_window_without_commit();
            w.color = color;
            w.surface.commit();
            c.dispatch_until("configure", |e| e.configures >= 1);
            c.ack_and_commit(&w);
            clients.push((c, w));
        }
        server.on_server(|h| {
            h.chord(&[ALT, F]); // window 3 floats at its tile (400, 300, 400, 300)
            h.key(ALT, KeyState::Pressed);
            h.pointer_to(600.0, 450.0);
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.pointer_to(2.0, 300.0);
        });
        // A floating window redraws at its new size after the configure.
        for (c, w) in &mut clients {
            c.roundtrip();
            c.ack_and_commit(w);
        }
        std::mem::forget(clients); // keep the connections for the rest of the test
    });
    for _ in 0..20 {
        harness.step();
    }
}

#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_capture_snap_preview() {
    let dir = std::env::var_os(crate::capture::CAPTURE_DIR_VAR).expect("set SASH_CAPTURE_DIR");
    let mut harness = Harness::new();
    drag_into_left_zone(&mut harness);
    assert!(
        harness.server.state.overlay.preview().is_some(),
        "preview is showing"
    );
    let mut renderer = renderer();
    let path = std::path::Path::new(&dir).join("m5-snap-preview.png");
    crate::capture::write_png(
        &mut renderer,
        &harness.server.state,
        (800, 600).into(),
        &path,
    )
    .expect("capture");
    println!("wrote {}", path.display());
}

/// Full-frame render time of the same scene with and without the snap preview.
#[test]
#[ignore = "needs a GPU"]
fn gpu_overlay_cost() {
    let mut harness = Harness::new();
    drag_into_left_zone(&mut harness);
    let mut renderer = renderer();
    let size: Size<i32, smithay::utils::Physical> = (800, 600).into();
    let mut target: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, (800, 600).into())
        .expect("offscreen buffer");
    let preview = harness.server.state.overlay_preview_for_bench();
    let mut measure = |with_preview: bool, renderer: &mut GlesRenderer| {
        harness
            .server
            .state
            .overlay
            .set_preview(with_preview.then_some(preview).flatten());
        let mut times = Vec::new();
        for _ in 0..300 {
            let start = Instant::now();
            let elements = render::output_elements(&harness.server.state, renderer, 1.0);
            let mut framebuffer = renderer.bind(&mut target).expect("bind");
            let mut damage = OutputDamageTracker::new(size, 1.0, Transform::Normal);
            let result = damage
                .render_output(
                    renderer,
                    &mut framebuffer,
                    0,
                    &elements,
                    sash_theme::Theme::DARK.page.rgba_f32(),
                )
                .expect("render");
            result.sync.wait().expect("GPU done");
            times.push(start.elapsed());
        }
        times.sort();
        times
    };
    let without = measure(false, &mut renderer);
    let with = measure(true, &mut renderer);
    let q = |t: &[Duration], p: f64| t[((t.len() - 1) as f64 * p) as usize].as_micros();
    for (name, t) in [("without preview", &without), ("with preview", &with)] {
        println!(
            "{name}: n={} p50={}us p95={}us p99={}us max={}us",
            t.len(),
            q(t, 0.5),
            q(t, 0.95),
            q(t, 0.99),
            t.last().unwrap().as_micros()
        );
    }
}

/// Prints what the GPU's EGL can import as dmabufs: formats with their modifiers, and
/// the EGL extensions dmabuf and sync depend on.
#[test]
#[ignore = "needs a GPU"]
fn gpu_dmabuf_formats() {
    use smithay::backend::renderer::ImportDma;
    let device = EGLDevice::enumerate()
        .expect("EGL device enumeration")
        .find(|d| d.render_device_path().is_ok())
        .expect("a GPU render node");
    println!("render node: {:?}", device.render_device_path());
    // Safety: as in `renderer`.
    let display = unsafe { EGLDisplay::new(device) }.expect("EGL display");
    for ext in display.extensions() {
        if ext.contains("dma_buf") || ext.contains("sync") || ext.contains("modifier") {
            println!("EGL extension: {ext}");
        }
    }
    let context = EGLContext::new(&display).expect("EGL context");
    let renderer = unsafe { GlesRenderer::new(context) }.expect("GLES renderer");
    let mut by_code = std::collections::BTreeMap::<String, Vec<String>>::new();
    for format in renderer.dmabuf_formats() {
        by_code
            .entry(format!("{:?}", format.code))
            .or_default()
            .push(format!("{:#x}", u64::from(format.modifier)));
    }
    println!("{} formats:", by_code.len());
    for (code, modifiers) in by_code {
        println!("  {code}: {}", modifiers.join(" "));
    }
}

/// A `size` dmabuf of one colour, made on the GPU, as a client would send it.
#[cfg(debug_assertions)]
fn colour_dmabuf(
    renderer: &mut GlesRenderer,
    size: (i32, i32),
    colour: [f32; 4],
) -> super::client::DmabufPlane {
    use smithay::backend::{
        allocator::Buffer,
        renderer::{Color32F, Frame, Renderer},
    };
    let dmabuf = crate::dmabuf::export_texture(renderer, Fourcc::Abgr8888, size.into(), |r, t| {
        let Ok(mut framebuffer) = r.bind(t) else {
            return false;
        };
        let physical: Size<i32, smithay::utils::Physical> = size.into();
        let Ok(mut frame) = r.render(&mut framebuffer, physical, Transform::Normal) else {
            return false;
        };
        let all = smithay::utils::Rectangle::from_size(physical);
        let [red, green, blue, alpha] = colour;
        frame
            .clear(Color32F::new(red, green, blue, alpha), &[all])
            .is_ok()
            && frame.finish().is_ok_and(|sync| sync.wait().is_ok())
    })
    .expect("export a texture as a dmabuf");
    assert_eq!(dmabuf.num_planes(), 1, "one-plane format");
    super::client::DmabufPlane {
        fd: dmabuf
            .handles()
            .next()
            .expect("a plane")
            .try_clone_to_owned()
            .expect("dup the plane fd"),
        offset: dmabuf.offsets().next().expect("offset"),
        stride: dmabuf.strides().next().expect("stride"),
        modifier: dmabuf.format().modifier.into(),
        fourcc: dmabuf.format().code as u32,
        size,
    }
}

/// Real dmabufs end to end: a tiled window and a popup whose buffers are dmabufs made
/// on the GPU, next to a shm window, rendered through the capture path and sampled.
/// Run: `SASH_CAPTURE_DIR=<dir> cargo test -p sash-wm -- --ignored --nocapture gpu_dmabuf`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_dmabuf_windows_and_popup() {
    use super::client::PopupSpec;
    use smithay::backend::renderer::ImportDma;
    let dir = std::env::var_os(crate::capture::CAPTURE_DIR_VAR).expect("set SASH_CAPTURE_DIR");
    let mut renderer = renderer();
    let red = colour_dmabuf(&mut renderer, (400, 600), [1.0, 0.0, 0.0, 1.0]);
    let blue = colour_dmabuf(&mut renderer, (50, 40), [0.0, 0.0, 1.0, 1.0]);
    let formats = renderer.dmabuf_formats().into_iter().collect();
    let mut harness = Harness::with_dmabuf_formats(formats);
    // The buffers' own pixels are checked: no inactive dim (M18b) over the unfocused one.
    harness.server.state.dim = false;
    let socket = harness.socket_path();
    harness.run_with_remote(move |_server| {
        let mut c1 = TestClient::connect(&socket);
        let w1 = c1.create_window_without_commit();
        w1.surface.commit();
        c1.dispatch_until("configure", |e| e.configures >= 1);
        c1.ack_and_commit(&w1);
        let mut c2 = TestClient::connect(&socket);
        let mut w2 = c2.create_window_without_commit();
        w2.color = 0xff_00_ff_00; // green, wl_shm
        w2.surface.commit();
        c2.dispatch_until("configure", |e| e.configures >= 1);
        c2.ack_and_commit(&w2); // 1 | 2
        c1.roundtrip();
        // Window 1 shows the red dmabuf at its 400x600 tile.
        let serial = c1.events.configure_serial.expect("configured");
        w1.xdg_surface.ack_configure(serial);
        let buffer = c1.dmabuf_buffer(&red);
        w1.surface.attach(Some(&buffer), 0, 0);
        w1.surface.damage_buffer(0, 0, 400, 600);
        w1.surface.commit();
        c1.roundtrip();
        // A blue dmabuf popup on window 2 at (410, 20).
        let menu = c2.create_popup(&w2.xdg_surface, PopupSpec::default(), None);
        c2.dispatch_until("popup configure", |e| e.configures >= 2);
        let serial = c2.events.configure_serial.expect("popup configured");
        menu.xdg_surface.ack_configure(serial);
        let buffer = c2.dmabuf_buffer(&blue);
        menu.surface.attach(Some(&buffer), 0, 0);
        menu.surface.damage_buffer(0, 0, 50, 40);
        menu.surface.commit();
        c2.roundtrip();
        std::mem::forget((c1, c2, w1, w2, menu));
    });
    for _ in 0..5 {
        harness.step();
    }
    let path = std::path::Path::new(&dir).join("m8-dmabuf.png");
    crate::capture::write_png(
        &mut renderer,
        &harness.server.state,
        (800, 600).into(),
        &path,
    )
    .expect("capture");
    println!("wrote {}", path.display());
    let decoder = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(&path).expect("png"),
    ));
    let mut reader = decoder.read_info().expect("png header");
    let mut pixels = vec![0; reader.output_buffer_size().expect("size")];
    reader.next_frame(&mut pixels).expect("png data");
    let at = |x: usize, y: usize| {
        let i = (y * 800 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    assert_eq!(at(200, 300), [255, 0, 0], "dmabuf window");
    assert_eq!(at(600, 300), [0, 255, 0], "shm window");
    assert_eq!(at(430, 40), [0, 0, 255], "dmabuf popup");
    assert_eq!(
        at(405, 300),
        [0, 255, 0],
        "the dmabuf window is clipped to its tile"
    );
}

/// Renders the output and the cursor (as the DRM backend composes a frame) into an
/// offscreen buffer and returns its RGBA pixels.
#[cfg(debug_assertions)]
fn frame_with_cursor(renderer: &mut GlesRenderer, state: &crate::state::Sash) -> Vec<u8> {
    use smithay::backend::renderer::ExportMem;
    use smithay::utils::{Buffer, Physical, Rectangle};
    let size: Size<i32, Physical> = (800, 600).into();
    let buffer_size = Size::<i32, Buffer>::from((800, 600));
    let mut target: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, buffer_size)
        .expect("offscreen buffer");
    let mut elements = render::cursor_elements(state, renderer, 1.0);
    elements.extend(render::output_elements(state, renderer, 1.0));
    let mapping = {
        let mut framebuffer = renderer.bind(&mut target).expect("bind");
        let mut damage = OutputDamageTracker::new(size, 1.0, Transform::Normal);
        damage
            .render_output(
                renderer,
                &mut framebuffer,
                0,
                &elements,
                render::clear_color(state),
            )
            .expect("render");
        renderer
            .copy_framebuffer(
                &framebuffer,
                Rectangle::from_size(buffer_size),
                Fourcc::Abgr8888,
            )
            .expect("copy")
    };
    renderer.map_texture(&mapping).expect("map").to_vec()
}

/// Renderer recovery (M11a): after the renderer is rebuilt (a new EGL context and
/// renderer on the same display, the old one dropped), a shm window, a dmabuf window and
/// a client cursor surface are drawn exactly as before, with no client committing
/// anything in between. Run: `cargo test -p sash-wm -- --ignored gpu_rebuild`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_rebuild_restores_windows_and_cursor_without_client_help() {
    use smithay::backend::renderer::ImportDma;
    let device = EGLDevice::enumerate()
        .expect("EGL device enumeration")
        .find(|d| d.render_device_path().is_ok())
        .expect("a GPU render node");
    // Safety: the display outlives every context made on it in this test.
    let display = unsafe { EGLDisplay::new(device) }.expect("EGL display");
    let new_renderer = || {
        let context = EGLContext::new(&display).expect("EGL context");
        unsafe { GlesRenderer::new(context) }.expect("GLES renderer")
    };
    // The client's GPU work happens on a renderer of its own.
    let mut client_gpu = new_renderer();
    let red = colour_dmabuf(&mut client_gpu, (400, 600), [1.0, 0.0, 0.0, 1.0]);
    let mut first = new_renderer();
    let formats = first.dmabuf_formats().into_iter().collect();
    let mut harness = Harness::with_dmabuf_formats(formats);
    // The buffers' own pixels are checked: no inactive dim (M18b) over the unfocused one.
    harness.server.state.dim = false;
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        let w1 = c1.create_window_without_commit();
        w1.surface.commit();
        c1.dispatch_until("configure", |e| e.configures >= 1);
        c1.ack_and_commit(&w1);
        let mut c2 = TestClient::connect(&socket);
        let mut w2 = c2.create_window_without_commit();
        w2.color = 0xff_00_ff_00; // green, wl_shm
        w2.surface.commit();
        c2.dispatch_until("configure", |e| e.configures >= 1);
        c2.ack_and_commit(&w2); // 1 | 2
        c1.roundtrip();
        let serial = c1.events.configure_serial.expect("configured");
        w1.xdg_surface.ack_configure(serial);
        let buffer = c1.dmabuf_buffer(&red);
        w1.surface.attach(Some(&buffer), 0, 0);
        w1.surface.damage_buffer(0, 0, 400, 600);
        w1.surface.commit();
        c1.roundtrip();
        // A white 16x16 cursor surface over window 1, hotspot at its top left.
        server.on_server(|h| h.pointer_to(100.0, 100.0));
        c1.roundtrip();
        let _cursor = c1.set_cursor_surface((16, 16), (0, 0));
        std::mem::forget((c1, c2, w1, w2, _cursor));
    });
    for _ in 0..5 {
        harness.step();
    }
    let state = &harness.server.state;
    let before = frame_with_cursor(&mut first, state);
    drop(first); // the old renderer, with every texture it imported, is gone
    let mut rebuilt = new_renderer();
    let after = frame_with_cursor(&mut rebuilt, state);
    let at = |pixels: &[u8], x: usize, y: usize| {
        let i = (y * 800 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    for pixels in [&before, &after] {
        assert_eq!(at(pixels, 200, 300), [255, 0, 0], "dmabuf window");
        assert_eq!(at(pixels, 600, 300), [0, 255, 0], "shm window");
        assert_eq!(at(pixels, 105, 105), [255, 255, 255], "cursor surface");
    }
    assert!(before == after, "the rebuilt renderer draws the same frame");
}

/// Ten coloured windows, floating and overlapping in a cascade; with `server_side`
/// they negotiated decorations (bar and border), else they have the border only. The
/// pointer rests on window 10's bar; window 10 has focus.
fn ten_floating(harness: &mut Harness, server_side: bool) {
    ten_floating_on(harness, server_side, (800, 600));
}

/// `ten_floating` on an output of `size`: the same cascade scaled to it (at 800x600,
/// windows of 360x260 every 40 px right and 30 px down).
/// Ten tiled windows with server-side decorations on a `(ow, oh)` output (M18a).
fn ten_tiled_on(harness: &mut Harness, size: (i32, i32)) {
    ten_tiled_behind(harness, size, false);
}

/// `ten_tiled_on`; with `behind`, every client's last buffer is 100 x 100 whatever its
/// tile (a slow client during a resize).
fn ten_tiled_behind(harness: &mut Harness, (ow, oh): (i32, i32), behind: bool) {
    harness.server.state.set_layout_area((ow, oh).into());
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut clients = Vec::new();
        for i in 0..10u32 {
            if i > 0 {
                server.pointer_over_focused();
            }
            let mut c = TestClient::connect(&socket);
            let mut w = c.create_window_without_commit();
            w.color = 0xff00_0000 | (0x1f * (i + 1)) << 16 | 0x4080;
            std::mem::forget(c.decorate(&w, None));
            w.surface.commit();
            c.dispatch_until("configure", |e| e.configures >= 1);
            c.ack_and_commit(&w);
            let acked = c.events.configures;
            clients.push((c, w, acked));
        }
        // Later tiles reconfigure earlier ones: ack only what is new (acking a serial
        // twice is a protocol error).
        for (c, w, acked) in &mut clients {
            c.roundtrip();
            if c.events.configures > *acked {
                c.ack_and_commit(w);
            }
            if behind {
                c.commit_size(w, (100, 100));
            }
        }
        std::mem::forget(clients);
    });
    for _ in 0..20 {
        harness.step();
    }
}

pub(super) fn ten_floating_on(harness: &mut Harness, server_side: bool, (ow, oh): (i32, i32)) {
    harness.server.state.set_layout_area((ow, oh).into());
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut clients = Vec::new();
        for i in 0..10u32 {
            let mut c = TestClient::connect(&socket);
            let mut w = c.create_window_without_commit();
            w.color = 0xff00_0000 | (0x1f * (i + 1)) << 16 | 0x4080;
            if server_side {
                std::mem::forget(c.decorate(&w, None));
            }
            w.surface.commit();
            c.dispatch_until("configure", |e| e.configures >= 1);
            c.ack_and_commit(&w);
            clients.push((c, w));
        }
        server.on_server(move |h| {
            h.chord(&[ALT, crate::tests::harness::keys::SHIFT, F]); // float all
            for i in 0..10 {
                let rect = crate::layout::Rect::new(
                    20 + ow / 20 * i,
                    20 + oh / 20 * i,
                    ow * 9 / 20,
                    oh * 13 / 30,
                );
                h.server
                    .state
                    .windows
                    .layout
                    .set_floating_rect(crate::layout::WindowId(i as u64 + 1), rect);
            }
            h.server.state.focus_window(crate::layout::WindowId(10));
            h.server.state.arrange();
            h.pointer_to(f64::from(ow) * 0.7, f64::from(oh) * 0.5);
        });
        for (c, w) in &mut clients {
            c.roundtrip();
            c.ack_and_commit(w);
        }
        std::mem::forget(clients);
    });
    for _ in 0..20 {
        harness.step();
    }
}

pub(super) fn percentiles(name: &str, mut t: Vec<Duration>) {
    t.sort();
    let q = |p: f64| t[((t.len() - 1) as f64 * p) as usize].as_micros();
    println!(
        "{name}: n={} p50={}us p95={}us p99={}us max={}us",
        t.len(),
        q(0.5),
        q(0.95),
        q(0.99),
        t.last().unwrap().as_micros()
    );
}

/// M11b measurements: full-frame render time with ten windows with bars (and with the
/// border only), frame times during a bar drag (damage tracked from frame to frame, as
/// the backends do), and pointer hit-testing on the decorations. With SASH_CAPTURE_DIR
/// set, also writes the decorated scene as a PNG (solid-colour test windows only).
#[test]
#[ignore = "needs a GPU"]
fn gpu_decorations_cost() {
    let size: Size<i32, smithay::utils::Physical> = (800, 600).into();
    let mut renderer = renderer();
    let mut target: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, (800, 600).into())
        .expect("offscreen buffer");
    for server_side in [false, true] {
        let mut harness = Harness::new();
        ten_floating(&mut harness, server_side);
        let mut times = Vec::new();
        for _ in 0..300 {
            let start = Instant::now();
            let elements = render::output_elements(&harness.server.state, &mut renderer, 1.0);
            let mut framebuffer = renderer.bind(&mut target).expect("bind");
            let mut damage = OutputDamageTracker::new(size, 1.0, Transform::Normal);
            let result = damage
                .render_output(
                    &mut renderer,
                    &mut framebuffer,
                    0,
                    &elements,
                    sash_theme::Theme::DARK.page.rgba_f32(),
                )
                .expect("render");
            result.sync.wait().expect("GPU done");
            times.push(start.elapsed());
        }
        let name = if server_side {
            "full frame, 10 windows with bars"
        } else {
            "full frame, 10 windows, border only"
        };
        percentiles(name, times);
        if !server_side {
            continue;
        }
        #[cfg(debug_assertions)]
        if let Some(dir) = std::env::var_os(crate::capture::CAPTURE_DIR_VAR) {
            let path = std::path::Path::new(&dir).join("m11b-ten-bars.png");
            crate::capture::write_png(
                &mut renderer,
                &harness.server.state,
                (800, 600).into(),
                &path,
            )
            .expect("capture");
            println!("wrote {}", path.display());
        }
        // Hit-testing: what is under the pointer, decorations included, at points
        // spread over the output.
        let state = &harness.server.state;
        let mut hits = Vec::new();
        let mut found = 0;
        for i in 0..20_000u32 {
            let at = (((i * 37) % 800) as f64 + 0.5, ((i * 53) % 600) as f64 + 0.5).into();
            let start = Instant::now();
            let decoration = state.decoration_at(at);
            let surface = state.surface_at(at);
            hits.push(start.elapsed());
            found += decoration.is_some() as u32 + surface.is_some() as u32;
        }
        assert!(found > 0);
        percentiles("hit test (decoration_at + surface_at)", hits);
        // A bar drag: window 10 grabbed by its bar and moved in a circle, one frame
        // per motion, the damage tracker kept.
        harness.button(BTN_LEFT, ButtonState::Pressed);
        assert!(harness.pointer_grabbed(), "a bar drag");
        let mut damage = OutputDamageTracker::new(size, 1.0, Transform::Normal);
        let mut frames = Vec::new();
        for step in 0..300 {
            let t = step as f64 / 60.0;
            let x = 560.0 - 100.0 + 100.0 * (2.0 * std::f64::consts::PI * t).cos();
            let y = 300.0 + 100.0 * (2.0 * std::f64::consts::PI * t).sin();
            let start = Instant::now();
            harness.pointer_to(x, y);
            harness.server.state.flush_pending_arrange();
            let elements = render::output_elements(&harness.server.state, &mut renderer, 1.0);
            let mut framebuffer = renderer.bind(&mut target).expect("bind");
            let result = damage
                .render_output(
                    &mut renderer,
                    &mut framebuffer,
                    0,
                    &elements,
                    render::clear_color(&harness.server.state),
                )
                .expect("render");
            result.sync.wait().expect("GPU done");
            frames.push(start.elapsed());
        }
        harness.button(BTN_LEFT, ButtonState::Released);
        percentiles("bar drag frame (motion, configure, render)", frames);
    }
}

/// Two floating windows with server-side decorations and rounded corners (M15b step
/// 2): window 1 a green wl_shm buffer (focused), window 2 a red dmabuf. Their outer
/// rectangles are `ROUNDED_RECTS`; titles are empty and the pointer is away from both.
/// With `abgr`, window 1's buffer is wl_shm ABGR8888 (the same green).
#[cfg(debug_assertions)]
const ROUNDED_RECTS: [(i32, i32, i32, i32); 2] = [(40, 40, 302, 235), (400, 300, 302, 235)];

#[cfg(debug_assertions)]
fn rounded_scene(renderer: &mut GlesRenderer, abgr: bool) -> Harness {
    use smithay::backend::renderer::ImportDma;
    // Client size: outer minus 1 px borders and the 32 px bar.
    let red = colour_dmabuf(renderer, (300, 201), [1.0, 0.0, 0.0, 1.0]);
    let formats = renderer.dmabuf_formats().into_iter().collect();
    let mut harness = Harness::with_dmabuf_formats(formats);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        c1.abgr_buffers = abgr;
        let mut w1 = c1.create_window_without_commit();
        w1.color = 0xff_00_ff_00;
        w1.toplevel.set_title(String::new());
        std::mem::forget(c1.decorate(&w1, None));
        w1.surface.commit();
        c1.dispatch_until("configure", |e| e.configures >= 1);
        c1.ack_and_commit(&w1);
        let mut c2 = TestClient::connect(&socket);
        let w2 = c2.create_window_without_commit();
        w2.toplevel.set_title(String::new());
        std::mem::forget(c2.decorate(&w2, None));
        w2.surface.commit();
        c2.dispatch_until("configure", |e| e.configures >= 1);
        c2.ack_and_commit(&w2);
        server.on_server(|h| {
            h.chord(&[ALT, crate::tests::harness::keys::SHIFT, F]); // float all
            let layout = &mut h.server.state.windows.layout;
            layout.set_radius(crate::layout::shape::RADIUS);
            for (i, (x, y, w, hh)) in ROUNDED_RECTS.into_iter().enumerate() {
                layout.set_floating_rect(
                    crate::layout::WindowId(i as u64 + 1),
                    crate::layout::Rect::new(x, y, w, hh),
                );
            }
            h.server.state.focus_window(crate::layout::WindowId(1));
            h.server.state.arrange();
            h.pointer_to(790.0, 10.0);
        });
        c1.roundtrip();
        c1.ack_and_commit(&w1);
        c2.roundtrip();
        let serial = c2.events.serials[&wayland_client::Proxy::id(&w2.xdg_surface)];
        w2.xdg_surface.ack_configure(serial);
        let buffer = c2.dmabuf_buffer(&red);
        w2.surface.attach(Some(&buffer), 0, 0);
        w2.surface.damage_buffer(0, 0, 300, 201);
        w2.surface.commit();
        c2.roundtrip();
        std::mem::forget((c1, c2, w1, w2));
    });
    for _ in 0..10 {
        harness.step();
    }
    harness
}

/// Renders the output at `scale` into an offscreen buffer: RGBA rows.
#[cfg(debug_assertions)]
pub(super) fn frame_at_scale(
    renderer: &mut GlesRenderer,
    state: &crate::state::Sash,
    scale: f64,
) -> (usize, usize, Vec<u8>) {
    frame_of(renderer, state, (800, 600), scale)
}

/// `frame_at_scale` on a logical output of `size`.
#[cfg(debug_assertions)]
pub(super) fn frame_of(
    renderer: &mut GlesRenderer,
    state: &crate::state::Sash,
    size: (i32, i32),
    scale: f64,
) -> (usize, usize, Vec<u8>) {
    use smithay::backend::renderer::ExportMem;
    use smithay::utils::{Buffer, Physical, Rectangle};
    let (w, h) = (
        (f64::from(size.0) * scale).round() as i32,
        (f64::from(size.1) * scale).round() as i32,
    );
    let size: Size<i32, Physical> = (w, h).into();
    let buffer_size = Size::<i32, Buffer>::from((w, h));
    let mut target: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, buffer_size)
        .expect("offscreen buffer");
    let elements = render::output_elements(state, renderer, scale);
    let mapping = {
        let mut framebuffer = renderer.bind(&mut target).expect("bind");
        let mut damage = OutputDamageTracker::new(size, scale, Transform::Normal);
        damage
            .render_output(
                renderer,
                &mut framebuffer,
                0,
                &elements,
                render::clear_color(state),
            )
            .expect("render");
        renderer
            .copy_framebuffer(
                &framebuffer,
                Rectangle::from_size(buffer_size),
                Fourcc::Abgr8888,
            )
            .expect("copy")
    };
    (
        w as usize,
        h as usize,
        renderer.map_texture(&mapping).expect("map").to_vec(),
    )
}

/// The output at `scale` as the CPU reference composes it (tests/reference.rs): the
/// clear colour, then every window in stacking order with its client's colour.
#[cfg(debug_assertions)]
fn reference_frame(
    state: &crate::state::Sash,
    contents: &[[f32; 3]],
    scale: f64,
) -> crate::tests::reference::Picture {
    reference_frame_on(state, contents, scale, (800, 600))
}

/// `reference_frame` on a logical output of `size`.
#[cfg(debug_assertions)]
fn reference_frame_on(
    state: &crate::state::Sash,
    contents: &[[f32; 3]],
    scale: f64,
    size: (i32, i32),
) -> crate::tests::reference::Picture {
    use crate::tests::reference::{Picture, Window, compose};
    let layout = &state.windows.layout;
    let area =
        crate::layout::gaps::Frame::plain(crate::layout::Rect::new(0, 0, size.0, size.1), scale);
    let mut picture = Picture::new(area.physical, state.theme().page);
    let mut stack = sash_text::TextStack::new();
    for visible in state.visible_windows() {
        let i = (visible.id.0 - 1) as usize;
        let content = contents[i];
        let paint = move |_: i32, _: i32| content;
        let frame = layout.frame(visible.id, scale).expect("frame");
        let window = Window {
            outer: visible.outer,
            decoration: visible.decoration,
            look: state.decoration_look(visible.id, true),
            radius: layout.radius(),
            title: None,
            client: &paint,
        };
        compose(&mut picture, &mut stack, state.theme(), &frame, &window);
    }
    picture
}

/// Rounded corners on the GPU against the CPU reference (M15b step 2), at scales 1,
/// 1.5 and 2: the three corners without buttons of a shm and a dmabuf window, pixel by
/// pixel within a tolerance; the cut-off corner shows the background. At each radius of the
/// setting `windows.corners`, 0 included (owner, 2027-01-02), and at the largest with the
/// pointer on the close button, whose square is nearest the curve. Then the same
/// frame from a rebuilt renderer: the masks survive a rebuild. With SASH_CAPTURE_DIR
/// set, writes the frames (solid-colour test windows only).
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_rounded`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_rounded_corners_match_the_cpu_reference() {
    let device = EGLDevice::enumerate()
        .expect("EGL device enumeration")
        .find(|d| d.render_device_path().is_ok())
        .expect("a GPU render node");
    // Safety: the display outlives every context made on it in this test.
    let display = unsafe { EGLDisplay::new(device) }.expect("EGL display");
    let new_renderer = || {
        let context = EGLContext::new(&display).expect("EGL context");
        unsafe { GlesRenderer::new(context) }.expect("GLES renderer")
    };
    let mut client_gpu = new_renderer();
    let mut harness = rounded_scene(&mut client_gpu, false);
    let mut renderer = new_renderer();
    const TOLERANCE: u8 = 3;
    // Window 1 green (shm), window 2 red (dmabuf).
    let contents = [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0]];
    use sash_theme::WindowCorners;
    let radii = WindowCorners::ALL.map(|c| (c.radius(), false));
    for (radius, hover) in radii
        .into_iter()
        .chain([(WindowCorners::Large.radius(), true)])
    {
        let state = &mut harness.server.state;
        state.windows.layout.set_radius(radius);
        // Window 1's close button, or nothing.
        let (x, y, ..) = ROUNDED_RECTS[0];
        let pointer = if hover { (x + 17, y + 17) } else { (790, 10) };
        state.decoration_hover((f64::from(pointer.0), f64::from(pointer.1)).into());
        let looks = state.decoration_look(crate::layout::WindowId(1), true);
        assert_eq!(looks.hover.is_some(), hover);
        let state = &harness.server.state;
        for scale in [1.0, 1.5, 2.0] {
            let (w, _h, pixels) = frame_at_scale(&mut renderer, state, scale);
            let at = |x: i32, y: i32| {
                let i = (y as usize * w + x as usize) * 4;
                [pixels[i], pixels[i + 1], pixels[i + 2]]
            };
            let reference = reference_frame(state, &contents, scale);
            let background = reference.at(2, 2);
            let mut worst = 0;
            let mut compared = 0;
            // Every pixel of each whole window and 2 px around it: the client, the bar,
            // the glyphs, the dim on the unfocused window, the outline, the cut corners.
            for i in 0..2 {
                let id = crate::layout::WindowId(i as u64 + 1);
                let p = state
                    .windows
                    .layout
                    .frame(id, scale)
                    .expect("frame")
                    .physical;
                for y in p.loc.y - 2..p.loc.y + p.size.h + 2 {
                    for x in p.loc.x - 2..p.loc.x + p.size.w + 2 {
                        let (want, got) = (reference.at(x, y), at(x, y));
                        let diff = (0..3).map(|k| want[k].abs_diff(got[k])).max().unwrap_or(0);
                        worst = worst.max(diff);
                        compared += 1;
                        assert!(
                            diff <= TOLERANCE,
                            "x{scale}, radius {radius}, window {}: pixel {x},{y} is {got:?}, the reference {want:?}",
                            i + 1
                        );
                    }
                }
                // The outermost corner pixel is cut off: background. Square: the outline.
                let (rx, ry) = (p.loc.x + p.size.w - 1, p.loc.y + p.size.h - 1);
                let cut = at(rx, ry) == background;
                assert_eq!(cut, radius > 0, "x{scale}, radius {radius}: the corner");
            }
            println!(
                "x{scale}, radius {radius}: {compared} pixels compared, worst difference {worst}"
            );
            if let Some(dir) = std::env::var_os(crate::capture::CAPTURE_DIR_VAR) {
                let png =
                    crate::capture::encode_png(&pixels, w as u32, (pixels.len() / 4 / w) as u32)
                        .expect("png");
                let path =
                    std::path::Path::new(&dir).join(format!("m15b-rounded-r{radius}-x{scale}.png"));
                std::fs::write(&path, png).expect("write");
                println!("wrote {}", path.display());
            }
        }
    }
    let state = &harness.server.state;
    let before = frame_at_scale(&mut renderer, state, 1.0);
    drop(renderer);
    let mut rebuilt = new_renderer();
    let after = frame_at_scale(&mut rebuilt, state, 1.0);
    assert!(
        before == after,
        "a rebuilt renderer draws the same rounded frame"
    );
}

/// A corners change reaches the screen (owner, 2027-01-02): still windows, one damage
/// tracker as on DRM; each frame after the radius changed is the one drawn from nothing. The
/// client's buffer is masked anew but says nothing of it, so the outline has to.
/// Run: `cargo test -p sash-wm -- --ignored gpu_a_corners_change_redraws`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_a_corners_change_redraws() {
    let mut client_gpu = renderer();
    let mut harness = rounded_scene(&mut client_gpu, false);
    let mut renderer = renderer();
    let mut kept = Kept::new(&mut renderer);
    let mut last = kept.frame(&mut renderer, &harness.server.state);
    use sash_theme::WindowCorners as C;
    for corners in [C::Large, C::None, C::Small, C::Normal, C::None, C::Large] {
        let state = &mut harness.server.state;
        state.settings.values.window_corners = corners;
        state.apply_setting("windows.corners");
        state.arrange();
        let frame = kept.frame(&mut renderer, state);
        let fresh = Kept::new(&mut renderer).frame(&mut renderer, state);
        assert!(frame != last, "{corners:?}: nothing changed");
        assert!(frame == fresh, "{corners:?}: an old corner is left");
        last = frame;
    }
}

/// M15b step 2 measurement: full-frame render time with ten floating windows with bars
/// (overlapping, all corners rounded), square (radius 0) and rounded (the constant),
/// on the headless GPU path; and the frames after a pointer motion over a bar (damage
/// tracked from frame to frame, as the backends do).
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_rounded_cost`.
#[test]
#[ignore = "needs a GPU"]
fn gpu_rounded_cost() {
    let size: Size<i32, smithay::utils::Physical> = (800, 600).into();
    let mut renderer = renderer();
    let mut target: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, (800, 600).into())
        .expect("offscreen buffer");
    let mut harness = Harness::new();
    ten_floating(&mut harness, true);
    // Alternating, twice each, so warm-up does not favour either; the first rounded
    // frame compiles the shaders (its max).
    let rounded = crate::layout::shape::RADIUS;
    for radius in [0, rounded, 0, rounded] {
        harness.server.state.windows.layout.set_radius(radius);
        let mut full = Vec::new();
        for _ in 0..300 {
            let start = Instant::now();
            let elements = render::output_elements(&harness.server.state, &mut renderer, 1.0);
            let mut framebuffer = renderer.bind(&mut target).expect("bind");
            let mut damage = OutputDamageTracker::new(size, 1.0, Transform::Normal);
            let result = damage
                .render_output(
                    &mut renderer,
                    &mut framebuffer,
                    0,
                    &elements,
                    sash_theme::Theme::DARK.page.rgba_f32(),
                )
                .expect("render");
            result.sync.wait().expect("GPU done");
            full.push(start.elapsed());
        }
        percentiles(
            &format!("full frame, 10 windows with bars, radius {radius}"),
            full,
        );
        // Damage-tracked frames while the hovered button changes (a pointer moving
        // over window 10's bar), so only the decorations are redrawn.
        let mut damage = OutputDamageTracker::new(size, 1.0, Transform::Normal);
        let mut tracked = Vec::new();
        for i in 0..300 {
            // Window 10's close button, then its bar.
            let x = if i % 2 == 0 { 396.0 } else { 560.0 };
            harness.server.state.decoration_hover((x, 306.0).into());
            let start = Instant::now();
            let elements = render::output_elements(&harness.server.state, &mut renderer, 1.0);
            let mut framebuffer = renderer.bind(&mut target).expect("bind");
            let result = damage
                .render_output(
                    &mut renderer,
                    &mut framebuffer,
                    0,
                    &elements,
                    sash_theme::Theme::DARK.page.rgba_f32(),
                )
                .expect("render");
            result.sync.wait().expect("GPU done");
            tracked.push(start.elapsed());
        }
        percentiles(
            &format!("hover frames, damage tracked, radius {radius}"),
            tracked,
        );
    }
}

/// After M15b (owner): full-frame render time with ten windows with bars, square and
/// rounded, at the owner's 5120x1440, at 3840x1080 and at 1920x1080, against the
/// 4.17 ms budget of a 240 Hz frame. Every frame is drawn whole (a new damage tracker
/// each time) and waited for on the GPU.
/// Run: `cargo test --release -p sash-wm -- --ignored --nocapture gpu_rounded_cost_by_resolution`.
#[test]
#[ignore = "needs a GPU"]
fn gpu_rounded_cost_by_resolution() {
    let mut renderer = renderer();
    // M18a: the owner's two outputs; the floating scene as before (no gaps on
    // floating windows) and ten tiles with the gaps.
    for ((w, h), tiled) in [
        ((5120, 1440), false),
        ((3440, 1440), false),
        ((5120, 1440), true),
        ((3440, 1440), true),
    ] {
        let size: Size<i32, smithay::utils::Physical> = (w, h).into();
        let mut target: GlesTexture = renderer
            .create_buffer(Fourcc::Abgr8888, (w, h).into())
            .expect("offscreen buffer");
        let scene = if tiled {
            "10 tiles"
        } else {
            "10 windows with bars"
        };
        use sash_theme::{WindowCorners as C, WindowGaps as G};
        // Normal first and last: the first run also compiles the shaders. Between them
        // the four ends of the two settings (owner, 2027-01-02).
        for (chosen, corners) in [
            (G::Normal, C::Normal),
            (G::None, C::None),
            (G::None, C::Large),
            (G::Large, C::None),
            (G::Large, C::Large),
            (G::Normal, C::Normal),
        ] {
            let mut harness = Harness::new();
            let layout = &mut harness.server.state.windows.layout;
            layout.set_gaps(crate::layout::gaps::Gaps::of(chosen));
            layout.set_radius(corners.radius());
            if tiled {
                ten_tiled_on(&mut harness, (w, h));
            } else {
                ten_floating_on(&mut harness, true, (w, h));
            }
            let mut times = Vec::new();
            for _ in 0..300 {
                let start = Instant::now();
                let elements = render::output_elements(&harness.server.state, &mut renderer, 1.0);
                let mut framebuffer = renderer.bind(&mut target).expect("bind");
                let mut damage = OutputDamageTracker::new(size, 1.0, Transform::Normal);
                let result = damage
                    .render_output(
                        &mut renderer,
                        &mut framebuffer,
                        0,
                        &elements,
                        sash_theme::Theme::DARK.page.rgba_f32(),
                    )
                    .expect("render");
                result.sync.wait().expect("GPU done");
                times.push(start.elapsed());
            }
            percentiles(
                &format!(
                    "{w}x{h}, full frame, {scene}, gaps {}, corners {}",
                    chosen.key(),
                    corners.key()
                ),
                times,
            );
        }
    }
}

/// M18b measurement: the cost of the inactive dim. Ten floating windows with bars
/// (one focused, nine dimmed) and ten tiles with the gaps (nine dimmed), rounded, at
/// 5120x1440 and 3440x1440; the dim off and on, alternating, twice each. Every frame is
/// drawn whole and waited for on the GPU.
/// Run: `cargo test --release -p sash-wm -- --ignored --nocapture gpu_dim_cost`.
#[test]
#[ignore = "needs a GPU"]
fn gpu_dim_cost() {
    let mut renderer = renderer();
    for ((w, h), tiled) in [
        ((5120, 1440), false),
        ((3440, 1440), false),
        ((5120, 1440), true),
        ((3440, 1440), true),
    ] {
        let size: Size<i32, smithay::utils::Physical> = (w, h).into();
        let mut target: GlesTexture = renderer
            .create_buffer(Fourcc::Abgr8888, (w, h).into())
            .expect("offscreen buffer");
        let mut harness = Harness::new();
        if tiled {
            harness
                .server
                .state
                .windows
                .layout
                .set_gaps(crate::layout::gaps::Gaps::DEFAULT);
            ten_tiled_on(&mut harness, (w, h));
        } else {
            ten_floating_on(&mut harness, true, (w, h));
        }
        harness
            .server
            .state
            .windows
            .layout
            .set_radius(crate::layout::shape::RADIUS);
        let scene = if tiled {
            "10 tiles with gaps"
        } else {
            "10 windows with bars"
        };
        for dim in [false, true, false, true] {
            harness.server.state.dim = dim;
            let mut times = Vec::new();
            for _ in 0..300 {
                let start = Instant::now();
                let elements = render::output_elements(&harness.server.state, &mut renderer, 1.0);
                let mut framebuffer = renderer.bind(&mut target).expect("bind");
                let mut damage = OutputDamageTracker::new(size, 1.0, Transform::Normal);
                let result = damage
                    .render_output(
                        &mut renderer,
                        &mut framebuffer,
                        0,
                        &elements,
                        render::clear_color(&harness.server.state),
                    )
                    .expect("render");
                result.sync.wait().expect("GPU done");
                times.push(start.elapsed());
            }
            let dim = if dim { "dim on" } else { "dim off" };
            percentiles(&format!("{w}x{h}, full frame, {scene}, {dim}"), times);
        }
    }
}

/// wl_shm ABGR8888 (sash-ui's byte order, M17 E1) through the real renderer: the
/// rounded scene with window 1's buffer in ABGR8888 renders exactly like the same scene
/// in ARGB8888, at scales 1, 1.5 and 2: imported, masked by the rounded-corner shader,
/// next to a dmabuf window in the same frame. A colour swap would turn the green
/// window's pixels into another colour.
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_abgr`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_abgr8888_renders_like_argb8888() {
    let mut client_gpu = renderer();
    let argb = rounded_scene(&mut client_gpu, false);
    let abgr = rounded_scene(&mut client_gpu, true);
    let mut gpu = renderer();
    for scale in [1.0, 1.5, 2.0] {
        let (w, h, a) = frame_at_scale(&mut gpu, &argb.server.state, scale);
        let (_, _, b) = frame_at_scale(&mut gpu, &abgr.server.state, scale);
        let differing = a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x != y).count();
        println!("ABGR8888 vs ARGB8888 at scale {scale}: {w}x{h}, {differing} pixels differ");
        assert_eq!(differing, 0, "scale {scale}");
        // The shm window's centre is green in both (not swapped to blue or red).
        let (cx, cy) = (
            ((ROUNDED_RECTS[0].0 + ROUNDED_RECTS[0].2 / 2) as f64 * scale) as usize,
            ((ROUNDED_RECTS[0].1 + ROUNDED_RECTS[0].3 / 2) as f64 * scale) as usize,
        );
        let i = (cy * w + cx) * 4;
        assert_eq!(
            &b[i..i + 4],
            &[0, 255, 0, 255],
            "scale {scale}: centre of window 1"
        );
        let _ = h;
    }
}

/// A sash-ui surface for the upload measurement: an opaque fill and a 64x64 square.
struct UploadView {
    square: sash_ui::Rect,
}

impl sash_ui::View for UploadView {
    fn draw(&mut self, canvas: &mut sash_ui::Canvas) {
        let (w, h) = canvas.size();
        canvas.fill(
            sash_ui::Rect::sized(w as i32, h as i32),
            sash_ui::Color::rgb(0x2C2C2E),
        );
        canvas.fill(self.square, sash_ui::Color::rgb(0x0A84FF));
    }
}

thread_local! {
    /// The renderer and damage tracker of the upload measurement, on the server thread.
    static UPLOAD_GPU: std::cell::RefCell<Option<(GlesRenderer, GlesTexture, OutputDamageTracker)>> =
        const { std::cell::RefCell::new(None) };
}

/// M17 E1: what a sash-ui surface's wl_shm ABGR8888 upload costs sash-wm on a
/// 5120x1440 output, for a 5120x64 bottom panel and a full-screen 5120x1440 surface,
/// each with full damage on every frame and with a 64x64 change. Per frame: the client
/// draws (CPU, timed by sash-ui) and commits; sash-wm builds the render elements (which
/// imports the buffer: a full texture upload, or only the damaged rectangles) and
/// waits for the GPU (glFinish), then renders the frame with a damage tracker kept
/// from frame to frame (as the backends do) and waits again.
/// Run: `cargo test --release -p sash-wm -- --ignored --nocapture gpu_shm_upload_cost`.
#[test]
#[ignore = "needs a GPU"]
fn gpu_shm_upload_cost() {
    use sash_ui::{Edges, Layer, Panel, PanelSpec, Rect as UiRect};
    const OUT: (i32, i32) = (5120, 1440);
    let all = Edges {
        top: true,
        bottom: true,
        left: true,
        right: true,
    };
    let cases = [
        ("panel 5120x64", Layer::Top, Edges::BOTTOM_BAR, (0, 64), 64),
        ("full screen 5120x1440", Layer::Background, all, (0, 0), 0),
    ];
    for (name, layer, anchor, size, zone) in cases {
        for full in [true, false] {
            let mut harness = Harness::new();
            harness.server.state.set_layout_area(OUT.into());
            UPLOAD_GPU.with(|gpu| {
                let mut renderer = renderer();
                let target: GlesTexture = renderer
                    .create_buffer(Fourcc::Abgr8888, OUT.into())
                    .expect("offscreen buffer");
                let tracker = OutputDamageTracker::new(OUT, 1.0, Transform::Normal);
                *gpu.borrow_mut() = Some((renderer, target, tracker));
            });
            let stream = harness.server.state.privileged_connection_for_tests();
            let spec = PanelSpec {
                layer,
                anchor,
                size,
                exclusive_zone: zone,
                margin: 0,
                margins: None,
                namespace: "sash-upload".into(),
                keyboard: sash_ui::Keyboard::None,
                output: None,
            };
            let label = format!(
                "{name}, {}",
                if full { "full damage" } else { "64x64 damage" }
            );
            harness.run_with_remote(move |server| {
                let view = UploadView {
                    square: UiRect::new(0, 0, 64, 64),
                };
                let mut panel = Panel::connect(stream, spec, view).expect("panel");
                let (tx, rx) = std::sync::mpsc::channel::<(Duration, Duration)>();
                let mut draws = Vec::new();
                let mut uploads = Vec::new();
                let mut frames = Vec::new();
                for i in 0..120u64 {
                    // The first commit may already have happened while connecting.
                    let target = if i == 0 { 1 } else { panel.stats().commits + 1 };
                    if i > 0 {
                        let old = panel.view().square;
                        let x = (old.x + 64) % (OUT.0 - 64);
                        panel.view_mut().square = UiRect::new(x, 0, 64, 64);
                        if full {
                            panel.damage_all();
                        } else {
                            panel.damage(old);
                            panel.damage(panel.view().square);
                        }
                    }
                    let deadline = Instant::now() + Duration::from_secs(5);
                    while panel.stats().commits < target || panel.stats().frame_callbacks < target {
                        assert!(
                            Instant::now() < deadline,
                            "{label}: frame {i}: no commit: {:?}",
                            panel.stats()
                        );
                        panel
                            .dispatch(Some(Duration::from_millis(1)))
                            .expect("panel");
                    }
                    let sent = tx.clone();
                    server.on_server(move |h| {
                        UPLOAD_GPU.with(|gpu| {
                            let mut gpu = gpu.borrow_mut();
                            let (renderer, target, tracker) = gpu.as_mut().expect("gpu");
                            let start = Instant::now();
                            let elements = render::output_elements(&h.server.state, renderer, 1.0);
                            renderer
                                .with_context(|gl| unsafe { gl.Finish() })
                                .expect("finish");
                            let upload = start.elapsed();
                            let mut framebuffer = renderer.bind(target).expect("bind");
                            let result = tracker
                                .render_output(
                                    renderer,
                                    &mut framebuffer,
                                    0,
                                    &elements,
                                    sash_theme::Theme::DARK.page.rgba_f32(),
                                )
                                .expect("render");
                            result.sync.wait().expect("GPU done");
                            sent.send((upload, start.elapsed())).expect("times");
                        });
                    });
                    let (upload, frame) = rx.recv().expect("times");
                    // The first frame creates the textures; it is reported apart.
                    if i == 0 {
                        println!(
                            "{label}: first frame: draw {}us, import {}us, frame {}us",
                            panel.stats().last_draw.as_micros(),
                            upload.as_micros(),
                            frame.as_micros()
                        );
                        continue;
                    }
                    draws.push(panel.stats().last_draw);
                    uploads.push(upload);
                    frames.push(frame);
                }
                percentiles(&format!("{label}: client draw (CPU)"), draws);
                percentiles(&format!("{label}: sash-wm import + finish"), uploads);
                percentiles(
                    &format!("{label}: sash-wm import + render + finish"),
                    frames,
                );
            });
            UPLOAD_GPU.with(|gpu| *gpu.borrow_mut() = None);
        }
    }
}

/// sash-ui's test panel (M17 E1) through the real renderer: the bottom 48 rows of the
/// frame are exactly the panel's own buffer (opaque, scale 1: the GPU copies what the
/// CPU drew, ABGR8888 to the screen without a swap or a blend).
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_panel`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_panel_shows_its_own_pixels() {
    use super::panel::{HEIGHT, TestPanel, pump, spec};
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    let expected = harness.run_with_remote(move |_| {
        let mut panel = sash_ui::Panel::connect(stream, spec(), TestPanel::new()).expect("panel");
        pump(&mut panel, "the first frame callback", |p| {
            p.stats().frame_callbacks == 1
        });
        let expected = panel.view_mut().expected();
        // The connection stays open while the frame is rendered.
        std::mem::forget(panel);
        expected
    });
    for _ in 0..5 {
        harness.step();
    }
    let mut gpu = renderer();
    let (w, h, frame) = frame_at_scale(&mut gpu, &harness.server.state, 1.0);
    let rows = &frame[(h - HEIGHT as usize) * w * 4..];
    let differing = rows
        .chunks(4)
        .zip(expected.chunks(4))
        .filter(|(a, b)| a != b)
        .count();
    println!(
        "panel on the GPU: {} pixels, {differing} differ from its buffer",
        rows.len() / 4
    );
    assert_eq!(rows.len(), expected.len());
    assert_eq!(differing, 0);
}

/// The E3 contact sheet: every Tabler glyph sash-ui embeds, as icon buttons in a
/// test panel, captured through sash-wm's offscreen path (owner, M17 E3).
/// Run: `SASH_CAPTURE_DIR=<dir> cargo test -p sash-wm -- --ignored --nocapture gpu_capture_icon`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_capture_icon_contact_sheet() {
    use std::{cell::RefCell, rc::Rc};

    use sash_ui::{
        Edges, IconLoader, Keyboard, Layer, Node, Panel, PanelSpec, Size, Surface, Symbol, Theme,
        Ui,
        icon::SymbolIcon,
        tree::{Align, Insets},
    };

    let dir = std::env::var_os(crate::capture::CAPTURE_DIR_VAR).expect("set SASH_CAPTURE_DIR");
    let mut harness = Harness::new();
    let stream = harness.server.state.privileged_connection_for_tests();
    harness.run_with_remote(move |_| {
        let loader = Rc::new(RefCell::new(IconLoader::new(vec![], vec![], "none", false)));
        let mut ui = Ui::new(
            Node::column()
                .padding(Insets::all(4))
                .width(Size::Flex(1))
                .height(Size::Flex(1)),
            Theme::dark(),
            Surface::Raised,
        );
        let root = ui.root();
        for row in Symbol::ALL.chunks(10) {
            let r = ui.add(
                root,
                Node::row()
                    .spacing(8)
                    .padding(Insets::all(4))
                    .align(Align::Center)
                    .group(),
            );
            for &symbol in row {
                ui.add(
                    r,
                    Node::icon_button(SymbolIcon::new(loader.clone(), symbol), symbol.label())
                        .icon_size(24),
                );
            }
        }
        let spec = PanelSpec {
            layer: Layer::Top,
            anchor: Edges::BOTTOM_BAR,
            size: (0, 88),
            exclusive_zone: 88,
            margin: 0,
            margins: None,
            namespace: "sash-ui icon contact sheet (tests only)".into(),
            keyboard: Keyboard::None,
            output: None,
        };
        let mut panel = Panel::connect(stream, spec, ui).expect("panel");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while panel.stats().frame_callbacks == 0 {
            assert!(std::time::Instant::now() < deadline, "no frame");
            panel
                .dispatch(Some(std::time::Duration::from_millis(5)))
                .expect("panel");
        }
        // The connection stays open while the frame is captured.
        std::mem::forget(panel);
    });
    for _ in 0..5 {
        harness.step();
    }
    let mut renderer = renderer();
    let path = std::path::Path::new(&dir).join("m17-e3-icon-contact-sheet.png");
    crate::capture::write_png(
        &mut renderer,
        &harness.server.state,
        (800, 600).into(),
        &path,
    )
    .expect("capture");
    println!("wrote {}", path.display());
}

/// The M18a gaps through the real renderer: three decorated tiles (1 | 2 / 3) on the
/// 800 x 600 output with the outer 13 and inner 8 px gaps and radius 13, captured at
/// scales 1, 1.5 and 2 into SASH_CAPTURE_DIR (m18a-gaps-x*.png) for the owner to look at:
/// every corner rounded, the hairline on every edge, the background in the gaps.
/// Run: `SASH_CAPTURE_DIR=<dir> cargo test -p sash-wm -- --ignored --nocapture gpu_capture_gaps`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_capture_gaps() {
    let dir = std::env::var_os(crate::capture::CAPTURE_DIR_VAR).expect("set SASH_CAPTURE_DIR");
    let mut harness = Harness::new();
    harness
        .server
        .state
        .windows
        .layout
        .set_gaps(crate::layout::gaps::Gaps::DEFAULT);
    harness
        .server
        .state
        .windows
        .layout
        .set_radius(crate::layout::shape::RADIUS);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut clients = Vec::new();
        for i in 0..3u32 {
            if i > 0 {
                server.pointer_over_focused();
            }
            let mut c = TestClient::connect(&socket);
            let mut w = c.create_window_without_commit();
            w.color = 0xff00_0000 | (0x30 + 0x30 * i) << 16 | 0x6040;
            std::mem::forget(c.decorate(&w, None));
            w.surface.commit();
            c.dispatch_until("configure", |e| e.configures >= 1);
            c.ack_and_commit(&w);
            let acked = c.events.configures;
            clients.push((c, w, acked));
        }
        // Later tiles reconfigure earlier ones: ack only what is new (acking a serial
        // twice is a protocol error).
        for (c, w, acked) in &mut clients {
            c.roundtrip();
            if c.events.configures > *acked {
                c.ack_and_commit(w);
            }
        }
        std::mem::forget(clients);
    });
    for _ in 0..20 {
        harness.step();
    }
    let mut gpu = renderer();
    for scale in [1.0, 1.5, 2.0] {
        let (w, _, pixels) = frame_at_scale(&mut gpu, &harness.server.state, scale);
        let png = crate::capture::encode_png(&pixels, w as u32, (pixels.len() / 4 / w) as u32)
            .expect("png");
        let path = std::path::Path::new(&dir).join(format!("m18a-gaps-x{scale}.png"));
        std::fs::write(&path, png).expect("write");
        println!("wrote {}", path.display());
    }
}

/// M18b captures for the owner: the theme's look on the real GPU path, dark and light,
/// at scales 1, 1.5 and 2. Two tiles (a light and a dark stand-in client; the unfocused
/// one dimmed) and a floating window with a title, focused, its close button hovered.
/// Run: `SASH_CAPTURE_DIR=<dir> cargo test -p sash-wm -- --ignored --nocapture gpu_capture_look`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_capture_look() {
    let dir = std::env::var_os(crate::capture::CAPTURE_DIR_VAR).expect("set SASH_CAPTURE_DIR");
    for (appearance, name) in [
        (sash_theme::Appearance::Dark, "dark"),
        (sash_theme::Appearance::Light, "light"),
    ] {
        let mut harness = Harness::new();
        let state = &mut harness.server.state;
        state.appearance = appearance;
        state
            .windows
            .layout
            .set_gaps(crate::layout::gaps::Gaps::DEFAULT);
        state
            .windows
            .layout
            .set_radius(crate::layout::shape::RADIUS);
        let socket = harness.socket_path();
        harness.run_with_remote(move |server| {
            let mut clients = Vec::new();
            // Stand-in clients: a light app, a dark app, then a dialog-sized one.
            for (i, color) in [0xffff_ffffu32, 0xff1d_2226, 0xfff3_f5f7]
                .into_iter()
                .enumerate()
            {
                if i > 0 {
                    server.pointer_over_focused();
                }
                let mut c = TestClient::connect(&socket);
                let mut w = c.create_window_without_commit();
                w.color = color;
                w.toplevel
                    .set_title(["Files", "Terminal", "Text Editor — notes.txt"][i].into());
                std::mem::forget(c.decorate(&w, None));
                w.surface.commit();
                c.dispatch_until("configure", |e| e.configures >= 1);
                c.ack_and_commit(&w);
                let acked = c.events.configures;
                clients.push((c, w, acked));
            }
            // Window 3 floats over the tiles, focused, the pointer on its close button.
            server.on_server(|h| {
                h.chord(&[ALT, F]);
                let layout = &mut h.server.state.windows.layout;
                layout.set_floating_rect(
                    crate::layout::WindowId(3),
                    crate::layout::Rect::new(220, 150, 420, 280),
                );
                h.server.state.focus_window(crate::layout::WindowId(3));
                h.server.state.arrange();
                h.pointer_to(238.0, 168.0);
            });
            for (c, w, acked) in &mut clients {
                c.roundtrip();
                if c.events.configures > *acked {
                    c.ack_and_commit(w);
                }
            }
            std::mem::forget(clients);
        });
        for _ in 0..20 {
            harness.step();
        }
        let mut gpu = renderer();
        for scale in [1.0, 1.5, 2.0] {
            let (w, _, pixels) = frame_at_scale(&mut gpu, &harness.server.state, scale);
            let png = crate::capture::encode_png(&pixels, w as u32, (pixels.len() / 4 / w) as u32)
                .expect("png");
            let path = std::path::Path::new(&dir).join(format!("m18b-{name}-x{scale}.png"));
            std::fs::write(&path, png).expect("write");
            println!("wrote {}", path.display());
        }
    }
}

/// Window motion through the real shaders (owner, 2026-12-10; motion.rs): a floating
/// window with a bar snaps to the right half; half way, at scales 1, 1.5 and 2, it is
/// drawn at the in-between rectangle: its client colour fills the drawn client area
/// (the old buffer scaled, option A: also its far corner, which the unscaled buffer
/// would not reach), and where it was and where it is going (outside the drawn
/// rectangle) show the background. Solid-colour test windows only.
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_motion_draws`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_motion_draws_at_the_drawn_rectangle() {
    const GREEN: u32 = 0xff_27_ae_60;
    let mut renderer = renderer();
    let mut harness = Harness::new();
    harness
        .server
        .state
        .windows
        .layout
        .set_gaps(crate::layout::gaps::Gaps::DEFAULT);
    harness
        .server
        .state
        .windows
        .layout
        .set_radius(crate::layout::shape::RADIUS);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        let mut w = c.create_window_without_commit();
        w.color = GREEN;
        std::mem::forget(c.decorate(&w, None));
        w.surface.commit();
        c.dispatch_until("configure", |e| e.configures >= 1);
        c.ack_and_commit(&w);
        server.on_server(|h| {
            h.chord(&[ALT, F]);
            let start = crate::layout::Rect::new(60, 60, 300, 200);
            h.server
                .state
                .windows
                .layout
                .set_floating_rect(crate::layout::WindowId(1), start);
            h.server.state.arrange();
            h.pointer_to(700.0, 580.0);
        });
        c.roundtrip();
        c.ack_and_commit(&w);
        c.roundtrip();
        std::mem::forget((c, w));
    });
    for _ in 0..10 {
        harness.step();
    }
    let start = harness.rect_of(1).expect("floating");
    // Snap to the right half with motion on, then stop half way. The client is never
    // asked to redraw meanwhile: its buffer keeps the old size.
    harness.server.state.motion.set_enabled(true);
    harness.server.state.motion.freeze_clock();
    harness.step();
    harness.chord(&[ALT, crate::tests::harness::keys::RIGHT]);
    let end = harness.rect_of(1).expect("snapped");
    assert_ne!(start, end);
    harness.step();
    harness
        .server
        .state
        .motion
        .advance(crate::motion::TRAVEL / 3);
    harness.step();
    let drawn = harness
        .server
        .state
        .motion
        .drawn(crate::layout::WindowId(1))
        .expect("moving");
    println!("start {start:?} end {end:?} drawn {drawn:?}");
    let state = &harness.server.state;
    let decoration = state
        .visible_windows()
        .iter()
        .find(|v| v.id.0 == 1)
        .expect("visible")
        .decoration;
    let inner = decoration.inner(drawn);
    let page = state.theme().page;
    let green = [0x27u8, 0xae, 0x60];
    for scale in [1.0, 1.5, 2.0] {
        let (w, _, pixels) = frame_at_scale(&mut renderer, state, scale);
        let at = |x: i32, y: i32| {
            let (px, py) = (
                (f64::from(x) * scale) as usize,
                (f64::from(y) * scale) as usize,
            );
            let i = (py * w + px) * 4;
            [pixels[i], pixels[i + 1], pixels[i + 2]]
        };
        let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 3);
        let page = {
            let c = page.rgba_f32();
            [c[0], c[1], c[2]].map(|v| (v * 255.0).round() as u8)
        };
        // Inside the drawn client area: the client, at both ends (scaled to fill).
        for (x, y) in [
            (inner.x + 20, inner.y + 20),
            (inner.x + inner.w / 2, inner.y + inner.h / 2),
            (inner.right() - 20, inner.bottom() - 20),
        ] {
            assert!(
                near(at(x, y), green),
                "x{scale}: client colour at ({x}, {y}), got {:?}",
                at(x, y)
            );
        }
        // Outside it: where it was and where it is going show the page.
        for (x, y) in [
            (start.x + 10, start.bottom() - 10),
            (end.right() - 10, end.y + 10),
        ] {
            let outside = x < drawn.x || x >= drawn.right() || y < drawn.y || y >= drawn.bottom();
            if outside {
                assert!(
                    near(at(x, y), page),
                    "x{scale}: background at ({x}, {y}), got {:?}",
                    at(x, y)
                );
            }
        }
        #[cfg(debug_assertions)]
        if let Some(dir) = std::env::var_os(crate::capture::CAPTURE_DIR_VAR) {
            let path = std::path::Path::new(&dir).join(format!("motion-half-way-x{scale}.png"));
            let file = std::fs::File::create(&path).expect("png file");
            let (pw, ph) = (
                (800.0 * scale).round() as u32,
                (600.0 * scale).round() as u32,
            );
            let mut encoder = png::Encoder::new(file, pw, ph);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("png header");
            writer.write_image_data(&pixels).expect("png data");
            println!("wrote {}", path.display());
        }
    }
}

/// Writes `pixels` (RGBA, 800x600 at `scale`) as `name` into SASH_CAPTURE_DIR, if set.
#[cfg(debug_assertions)]
pub(super) fn save_frame(name: &str, scale: f64, pixels: &[u8]) {
    let side = |v: f64| (v * scale).round() as u32;
    save_picture(name, (side(800.0), side(600.0)), pixels);
}

/// `save_frame` for a picture of `size` (device pixels).
#[cfg(debug_assertions)]
pub(super) fn save_picture(name: &str, size: (u32, u32), pixels: &[u8]) {
    let Some(dir) = std::env::var_os(crate::capture::CAPTURE_DIR_VAR) else {
        return;
    };
    let path = std::path::Path::new(&dir).join(name);
    let file = std::fs::File::create(&path).expect("png file");
    let mut encoder = png::Encoder::new(file, size.0, size.1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().expect("png header");
    writer.write_image_data(pixels).expect("png data");
    println!("wrote {}", path.display());
}

/// A closing window (owner, 2026-12-10; ghosts.rs): after its surface is gone, its last
/// frame and bar are drawn fading out and shrinking to 95% about the centre for 144 ms,
/// then nothing; with motion off it is gone at once. Scales 1, 1.5 and 2.
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_closing_window`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_closing_window_fades_out_from_its_last_frame() {
    use crate::motion::FADE;
    const GREEN: u32 = 0xff_27_ae_60;
    let green = [0x27u8, 0xae, 0x60];
    let mut renderer = renderer();
    for motion in [true, false] {
        let mut harness = Harness::new();
        let layout = &mut harness.server.state.windows.layout;
        layout.set_gaps(crate::layout::gaps::Gaps::DEFAULT);
        layout.set_radius(crate::layout::shape::RADIUS);
        let socket = harness.socket_path();
        harness.run_with_remote(move |server| {
            let mut c = TestClient::connect(&socket);
            let mut w = c.create_window_without_commit();
            w.color = GREEN;
            std::mem::forget(c.decorate(&w, None));
            w.surface.commit();
            c.dispatch_until("configure", |e| e.configures >= 1);
            c.ack_and_commit(&w);
            server.on_server(|h| {
                h.chord(&[ALT, F]);
                let rect = crate::layout::Rect::new(200, 150, 400, 300);
                h.server
                    .state
                    .windows
                    .layout
                    .set_floating_rect(crate::layout::WindowId(1), rect);
                h.server.state.arrange();
            });
            c.roundtrip();
            c.ack_and_commit(&w);
            c.roundtrip();
            std::mem::forget((c, w));
        });
        for _ in 0..10 {
            harness.step();
        }
        let outer = harness.rect_of(1).expect("floating");
        harness.server.state.motion.set_enabled(motion);
        harness.server.state.motion.freeze_clock();
        harness.step();
        let page = {
            let c = harness.server.state.theme().page.rgba_f32();
            [c[0], c[1], c[2]].map(|v| (v * 255.0).round() as u8)
        };
        // A frame drawn with the window keeps it.
        let (w, _, pixels) = frame_at_scale(&mut renderer, &harness.server.state, 1.0);
        let centre = (outer.x + outer.w / 2, outer.y + outer.h / 2);
        let i = (centre.1 as usize * w + centre.0 as usize) * 4;
        assert_eq!(&pixels[i..i + 3], &green, "drawn before it closes");
        // The toplevel goes away (as when its client destroys it).
        let surface = harness
            .server
            .state
            .windows
            .by_id(crate::layout::WindowId(1))
            .and_then(|m| m.window.toplevel().map(|t| t.wl_surface().clone()))
            .expect("surface");
        harness.server.state.forget_toplevel(&surface);
        assert_eq!(harness.rect_of(1), None, "out of the layout at once");
        assert_eq!(
            harness.server.state.ghosts.borrow().counts().1,
            usize::from(motion)
        );
        harness.server.state.motion.advance(FADE / 2);
        harness.step();
        for scale in [1.0, 1.5, 2.0] {
            let (w, _, pixels) = frame_at_scale(&mut renderer, &harness.server.state, scale);
            let at = |x: i32, y: i32| {
                let (px, py) = (
                    (f64::from(x) * scale) as usize,
                    (f64::from(y) * scale) as usize,
                );
                let i = (py * w + px) * 4;
                [pixels[i], pixels[i + 1], pixels[i + 2]]
            };
            let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 3);
            let c = at(centre.0, centre.1 + 40);
            if motion {
                // Half way: part green, part page, never either.
                assert!(
                    !near(c, green) && !near(c, page),
                    "x{scale}: a blend at the centre, got {c:?}"
                );
                for k in 0..3 {
                    let between = |a: u8, b: u8| c[k] >= a.min(b) && c[k] <= a.max(b);
                    assert!(between(green[k], page[k]), "x{scale}: {c:?}");
                }
                // It has shrunk: just inside its old edge shows the page.
                for (x, y) in [
                    (outer.x + 3, centre.1 + 40),
                    (outer.right() - 4, centre.1 + 40),
                ] {
                    assert!(
                        near(at(x, y), page),
                        "x{scale}: page at ({x}, {y}), got {:?}",
                        at(x, y)
                    );
                }
                save_frame(&format!("closing-half-way-x{scale}.png"), scale, &pixels);
            } else {
                assert!(near(c, page), "x{scale}: off: gone at once, got {c:?}");
            }
        }
        // While it fades, frames are wanted; then none, and nothing is drawn.
        harness.server.state.motion.advance(FADE);
        harness.step();
        assert_eq!(harness.server.state.ghosts.borrow().counts().1, 0);
        let (w, _, pixels) = frame_at_scale(&mut renderer, &harness.server.state, 1.0);
        let i = (centre.1 as usize * w + centre.0 as usize) * 4;
        assert_eq!(&pixels[i..i + 3], &page, "gone after the fade");
    }
}

/// A focus change (owner, 2026-12-10; step 3): half way through the 144 ms cross-fade
/// the bars of the window losing focus and the one gaining it are both between the two
/// bar tones; at the end each is its token. Scales 1, 1.5 and 2.
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_focus_cross_fade`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_focus_cross_fade() {
    use crate::motion::FADE;
    let mut renderer = renderer();
    let mut harness = Harness::new();
    let layout = &mut harness.server.state.windows.layout;
    layout.set_gaps(crate::layout::gaps::Gaps::DEFAULT);
    layout.set_radius(crate::layout::shape::RADIUS);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c = TestClient::connect(&socket);
        for (i, color) in [(1u64, 0xff_27_ae_60u32), (2, 0xff_2d_6c_df)] {
            let mut w = c.create_window_without_commit();
            w.color = color;
            std::mem::forget(c.decorate(&w, None));
            let seen = c.events.configures;
            w.surface.commit();
            c.dispatch_until("configure", |e| e.configures > seen);
            c.ack_and_commit(&w);
            c.roundtrip();
            server.on_server(move |h| {
                h.server.state.focus_window(crate::layout::WindowId(i));
                h.chord(&[ALT, F]);
                let x = if i == 1 { 40 } else { 420 };
                let rect = crate::layout::Rect::new(x, 150, 340, 260);
                h.server
                    .state
                    .windows
                    .layout
                    .set_floating_rect(crate::layout::WindowId(i), rect);
                h.server.state.arrange();
            });
            c.roundtrip();
            c.ack_and_commit(&w);
            c.roundtrip();
            std::mem::forget(w);
        }
        std::mem::forget(c);
    });
    for _ in 0..10 {
        harness.step();
    }
    let state = &mut harness.server.state;
    state.motion.set_enabled(true);
    state.motion.freeze_clock();
    harness.step();
    let bar_of = |id: u64, h: &Harness| {
        let r = h.rect_of(id).expect("floating");
        (r.x + r.w - 40, r.y + 8)
    };
    let (one, two) = (bar_of(1, &harness), bar_of(2, &harness));
    let theme = *harness.server.state.theme();
    let rgb = |c: sash_theme::Color| [c.r(), c.g(), c.b()];
    let (focused, unfocused) = (rgb(theme.bar(true)), rgb(theme.bar(false)));
    // Window 2 has focus; a frame keeps its title, then focus moves to 1.
    let _ = frame_at_scale(&mut renderer, &harness.server.state, 1.0);
    harness
        .server
        .state
        .focus_window(crate::layout::WindowId(1));
    harness.step();
    let _ = frame_at_scale(&mut renderer, &harness.server.state, 1.0);
    harness.server.state.motion.advance(FADE / 4);
    harness.step();
    for scale in [1.0, 1.5, 2.0] {
        let (w, _, pixels) = frame_at_scale(&mut renderer, &harness.server.state, scale);
        let at = |(x, y): (i32, i32)| {
            let i = ((f64::from(y) * scale) as usize * w + (f64::from(x) * scale) as usize) * 4;
            [pixels[i], pixels[i + 1], pixels[i + 2]]
        };
        for (point, name) in [(one, "gaining"), (two, "losing")] {
            let c = at(point);
            assert!(
                c != focused && c != unfocused,
                "x{scale}: {name} mixed, got {c:?}"
            );
            for k in 0..3 {
                let (a, b) = (focused[k], unfocused[k]);
                assert!(
                    c[k] >= a.min(b) && c[k] <= a.max(b),
                    "x{scale}: {name} {c:?}"
                );
            }
        }
        save_frame(&format!("focus-quarter-way-x{scale}.png"), scale, &pixels);
    }
    harness.server.state.motion.advance(FADE);
    harness.step();
    let (w, _, pixels) = frame_at_scale(&mut renderer, &harness.server.state, 1.0);
    let at = |(x, y): (i32, i32)| {
        let i = (y as usize * w + x as usize) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    assert_eq!(at(one), focused, "the focused tone at the end");
    assert_eq!(at(two), unfocused, "the unfocused tone at the end");
}

/// The launcher (owner, 2026-12-10; step 4): the layer surface the shell put a dismiss
/// grab on fades in, grows from 95% and rises 13 px from the dock's side (the bottom)
/// over 144 ms; destroyed, its last frame fades out and sinks over 89 ms. A layer
/// surface without the grab is drawn at once.
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_launcher_opens_and_closes`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_launcher_opens_and_closes() {
    use super::client::layer::LayerSpec;
    use crate::motion::{FADE, STEP};
    use wayland_client::Connection;
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
    };
    const LAUNCHER: [u8; 3] = [0x20, 0x40, 0x60];
    let mut renderer = renderer();
    let mut harness = Harness::new();
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(crate::trust::Role::Shell);
    // The light page: a shadow on it is many steps of its 255, on the dark one three.
    harness.server.state.appearance = sash_theme::Appearance::Light;
    harness.server.state.motion.set_enabled(true);
    harness.server.state.motion.freeze_clock();
    let (shell, launcher, grab) = harness.run_with_remote(move |_server| {
        let mut shell =
            TestClient::from_connection(Connection::from_socket(stream).expect("connection"));
        // Centred on 800 x 600: x 300..500, y 250..350.
        let launcher = shell.map_layer(&LayerSpec::centered(
            Layer::Overlay,
            (200, 100),
            KeyboardInteractivity::Exclusive,
        ));
        let grab = shell.dismiss_grab(&launcher.surface);
        (shell, launcher, grab)
    });
    harness.step();
    let page = {
        let c = harness.server.state.theme().page.rgba_f32();
        [c[0], c[1], c[2]].map(|v| (v * 255.0).round() as u8)
    };
    let sample = |renderer: &mut GlesRenderer, h: &Harness, points: &[(i32, i32)]| {
        let (w, _, pixels) = frame_at_scale(renderer, &h.server.state, 1.0);
        let out: Vec<[u8; 3]> = points
            .iter()
            .map(|(x, y)| {
                let i = (*y as usize * w + *x as usize) * 4;
                [pixels[i], pixels[i + 1], pixels[i + 2]]
            })
            .collect();
        (out, pixels)
    };
    let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 3);
    // The first frame it is drawn: transparent.
    let (c, _) = sample(&mut renderer, &harness, &[(400, 300)]);
    assert!(near(c[0], page), "transparent at first: {:?}", c[0]);
    // A quarter of the way: part shown; lower and smaller, so its top edge shows page.
    harness.server.state.motion.advance(FADE / 4);
    harness.step();
    let (c, pixels) = sample(&mut renderer, &harness, &[(400, 300), (400, 251)]);
    assert!(
        !near(c[0], page) && !near(c[0], LAUNCHER),
        "fading in: {:?}",
        c[0]
    );
    assert!(near(c[1], page), "risen from below: {:?}", c[1]);
    save_frame("launcher-opening-quarter.png", 1.0, &pixels);
    // Its glass and shadow from here on (this scene's bare page has nothing to blur).
    let (shell, launcher, grab) = harness.run_with_remote(move |_server| {
        let mut shell = shell;
        shell.glass_panel(&launcher.surface, (200, 100), true);
        (shell, launcher, grab)
    });
    // Open: exactly where the shell put it.
    harness.server.state.motion.advance(FADE);
    harness.step();
    let (c, _) = sample(
        &mut renderer,
        &harness,
        &[(400, 300), (301, 251), (498, 348)],
    );
    for colour in c {
        assert_eq!(colour, LAUNCHER, "at rest");
    }
    // Its glass's shadow under it, a little below its bottom edge (glass_shadow.rs).
    let (c, _) = sample(&mut renderer, &harness, &[(400, 380)]);
    let shadow = c[0];
    assert!(shadow[0] < page[0] - page[0] / 20, "{shadow:?} on {page:?}");
    // The shell destroys it: its last frame sinks and fades out.
    harness.run_with_remote(move |_server| {
        let mut shell = shell;
        drop(grab);
        launcher.layer.destroy();
        launcher.surface.destroy();
        shell.roundtrip();
        std::mem::forget(shell);
    });
    harness.step();
    let _ = sample(&mut renderer, &harness, &[(400, 300)]);
    harness.server.state.motion.advance(STEP / 2);
    harness.step();
    let (c, pixels) = sample(&mut renderer, &harness, &[(400, 300), (400, 349)]);
    assert!(!near(c[0], page), "still fading out: {:?}", c[0]);
    assert!(!near(c[1], page), "sunk towards the dock: {:?}", c[1]);
    save_frame("launcher-closing-half.png", 1.0, &pixels);
    // Its shadow goes with it: at four fifths it has sunk its 13 px and faded in part, so
    // the same place under it is between what it was at rest and the page.
    harness.server.state.motion.advance(STEP * 3 / 10);
    harness.step();
    let (c, _) = sample(&mut renderer, &harness, &[(400, 393)]);
    println!("under it: {shadow:?} at rest, {:?} closing", c[0]);
    let (dark, now) = (page[0] - shadow[0], page[0] - c[0][0]);
    assert!(now > dark / 5 && now < dark * 4 / 5, "{now} of {dark}");
    harness.server.state.motion.advance(STEP);
    harness.step();
    let (c, _) = sample(&mut renderer, &harness, &[(400, 300), (400, 380)]);
    assert!(near(c[0], page), "gone: {:?}", c[0]);
    assert_eq!(c[1], page, "its shadow too");
    // Its last picture's textures are let go once it has faded (optimisation pass,
    // 2026-12-20: they were kept until the launcher opened again).
    assert!(
        harness
            .server
            .state
            .ghosts
            .borrow()
            .launcher
            .closing
            .is_none(),
        "the launcher's last picture is let go"
    );
}

/// Window motion cost (owner, 2026-12-10): ten tiles with bars' worth of decorations,
/// gaps and rounded corners at 5120x1440 and 3440x1440, all ten travelling at once
/// (tile-all from a cascade, and float-all back into the cascade), every frame of each
/// 233 ms motion at 240 Hz drawn whole and waited for on the GPU; against still frames
/// of the same scene. The clients never redraw meanwhile, so every frame scales.
/// Run: `cargo test --release -p sash-wm -- --ignored --nocapture gpu_motion_cost`.
#[test]
#[ignore = "needs a GPU"]
fn gpu_motion_cost() {
    use crate::tests::harness::keys::{SHIFT, T};
    let mut renderer = renderer();
    for (w, h) in [(5120, 1440), (3440, 1440)] {
        let size: Size<i32, smithay::utils::Physical> = (w, h).into();
        let mut target: GlesTexture = renderer
            .create_buffer(Fourcc::Abgr8888, (w, h).into())
            .expect("offscreen buffer");
        let mut harness = Harness::new();
        harness
            .server
            .state
            .windows
            .layout
            .set_gaps(crate::layout::gaps::Gaps::DEFAULT);
        harness
            .server
            .state
            .windows
            .layout
            .set_radius(crate::layout::shape::RADIUS);
        ten_tiled_on(&mut harness, (w, h));
        let mut draw = |harness: &mut Harness| {
            let start = Instant::now();
            let elements = render::output_elements(&harness.server.state, &mut renderer, 1.0);
            let mut framebuffer = renderer.bind(&mut target).expect("bind");
            let mut damage = OutputDamageTracker::new(size, 1.0, Transform::Normal);
            let result = damage
                .render_output(
                    &mut renderer,
                    &mut framebuffer,
                    0,
                    &elements,
                    sash_theme::Theme::DARK.page.rgba_f32(),
                )
                .expect("render");
            result.sync.wait().expect("GPU done");
            start.elapsed()
        };
        let mut still = Vec::new();
        for _ in 0..300 {
            still.push(draw(&mut harness));
        }
        harness.server.state.motion.set_enabled(true);
        harness.server.state.motion.freeze_clock();
        let frame = Duration::from_micros(1_000_000 / 240);
        let mut moving = Vec::new();
        let mut frames_per_motion = Vec::new();
        for run in 0..6 {
            if run % 2 == 0 {
                // Float all, then into a cascade.
                harness.chord(&[ALT, SHIFT, F]);
                for i in 0..10 {
                    let rect = crate::layout::Rect::new(
                        20 + w / 20 * i,
                        20 + h / 20 * i,
                        w * 9 / 20,
                        h * 13 / 30,
                    );
                    harness
                        .server
                        .state
                        .windows
                        .layout
                        .set_floating_rect(crate::layout::WindowId(i as u64 + 1), rect);
                }
                harness.server.state.arrange();
            } else {
                harness.chord(&[ALT, SHIFT, T]);
            }
            harness.server.state.frame_started();
            let mut n = 0;
            loop {
                harness.server.state.motion.advance(frame);
                harness.server.state.frame_started();
                let moving_now = (1..=10).any(|id| {
                    harness
                        .server
                        .state
                        .motion
                        .drawn(crate::layout::WindowId(id))
                        .is_some()
                });
                if !moving_now {
                    break;
                }
                moving.push(draw(&mut harness));
                n += 1;
            }
            frames_per_motion.push(n);
        }
        println!("{w}x{h}: frames per motion {frames_per_motion:?}");
        percentiles(&format!("{w}x{h}, 10 tiles still"), still);
        percentiles(&format!("{w}x{h}, 10 windows travelling"), moving);
    }
}

/// Minimize (owner, 2026-12-10; docs/design.md, "Motion"): the window travels into the
/// dock tile the shell reported (set_icon_rect), keeping its proportions, while it
/// fades, over 233 ms; the layout changes at once. Restored, it grows back out of the
/// tile. Off: it simply goes and comes back.
#[test]
#[ignore = "needs a GPU (EGL)"]
#[cfg(debug_assertions)]
fn gpu_minimize_travels_into_the_dock_tile_and_restore_grows_out_of_it() {
    use super::client::layer::LayerSpec;
    use crate::{
        ghosts::fit_into,
        layout::{Rect, WindowId},
        motion::TRAVEL,
    };
    use wayland_client::Connection;
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
    };
    const GREEN: u32 = 0xff_27_ae_60;
    let green = [0x27u8, 0xae, 0x60];
    let mut renderer = renderer();
    for motion in [true, false] {
        let mut harness = Harness::new();
        let stream = harness
            .server
            .state
            .privileged_connection_for_tests_as(crate::trust::Role::Shell);
        let socket = harness.socket_path();
        let (mut shell, identifier) = harness.run_with_remote(move |server| {
            let mut c = TestClient::connect(&socket);
            let mut w = c.create_window_without_commit();
            w.color = GREEN;
            w.toplevel.set_title("minimized".into());
            std::mem::forget(c.decorate(&w, None));
            w.surface.commit();
            c.dispatch_until("configure", |e| e.configures >= 1);
            c.ack_and_commit(&w);
            server.on_server(|h| {
                h.chord(&[ALT, F]);
                let rect = Rect::new(20, 20, 300, 200);
                h.server
                    .state
                    .windows
                    .layout
                    .set_floating_rect(WindowId(1), rect);
                h.server.state.arrange();
            });
            c.roundtrip();
            c.ack_and_commit(&w);
            c.roundtrip();
            std::mem::forget((c, w));
            // The shell: a "dock" (centred: x 300..500, y 250..350) with the window's
            // tile at (50, 20) in it, 55 x 55: (350, 270) on the output.
            let mut shell =
                TestClient::from_connection(Connection::from_socket(stream).expect("connection"));
            let dock = shell.map_layer(&LayerSpec::centered(
                Layer::Top,
                (200, 100),
                KeyboardInteractivity::None,
            ));
            shell.dispatch_until("the window listed", |e| {
                e.shell.identifier("minimized").is_some()
            });
            let identifier = shell.events.shell.identifier("minimized").unwrap();
            shell
                .shell()
                .set_icon_rect(identifier.clone(), &dock.surface, 50, 20, 55, 55);
            shell.roundtrip();
            std::mem::forget(dock);
            (shell, identifier)
        });
        for _ in 0..10 {
            harness.step();
        }
        let tile = Rect::new(350, 270, 55, 55);
        assert_eq!(
            harness.server.state.icon_rect(WindowId(1)),
            Some(tile),
            "the tile on the output"
        );
        let outer = harness.rect_of(1).expect("floating");
        harness.server.state.motion.set_enabled(motion);
        harness.server.state.motion.freeze_clock();
        harness.step();
        let page = {
            let c = harness.server.state.theme().page.rgba_f32();
            [c[0], c[1], c[2]].map(|v| (v * 255.0).round() as u8)
        };
        let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 3);
        let at = |pixels: &[u8], w: usize, (x, y): (i32, i32)| {
            let i = (y as usize * w + x as usize) * 4;
            [pixels[i], pixels[i + 1], pixels[i + 2]]
        };
        let centre = |r: Rect| (r.x + r.w / 2, r.y + r.h / 2);
        // A frame drawn with the window keeps it.
        let (w, _, pixels) = frame_at_scale(&mut renderer, &harness.server.state, 1.0);
        assert!(near(at(&pixels, w, centre(outer)), green), "drawn first");
        harness.server.state.minimize_window(WindowId(1));
        assert_eq!(harness.rect_of(1), None, "out of the layout at once");
        assert_eq!(
            harness.server.state.ghosts.borrow().counts().1,
            usize::from(motion)
        );
        harness.server.state.motion.advance(TRAVEL / 4);
        harness.step();
        let (w, _, pixels) = frame_at_scale(&mut renderer, &harness.server.state, 1.0);
        save_frame(&format!("minimize-quarter-{motion}.png"), 1.0, &pixels);
        let fitted = fit_into(outer, tile);
        assert_eq!(fitted, Rect::new(350, 279, 55, 37), "proportions kept");
        if motion {
            // A quarter of the way: smaller and nearer the tile; its old top-left
            // corner shows the page; its drawn centre is the window, fading.
            let drawn = {
                let ghosts = harness.server.state.ghosts.borrow();
                let leaving = ghosts.closing().next().expect("minimizing");
                leaving.outer_at(harness.server.state.motion.frame_time(), tile)
            };
            assert!(drawn.w < outer.w && drawn.w > fitted.w, "{drawn:?}");
            assert!(drawn.x > outer.x && drawn.y > outer.y, "{drawn:?}");
            assert!(near(at(&pixels, w, (outer.x + 20, outer.y + 60)), page));
            let c = at(&pixels, w, centre(drawn));
            assert!(!near(c, page), "the window, fading: {c:?}");
            for k in 0..3 {
                assert!(c[k] >= green[k].min(page[k]) && c[k] <= green[k].max(page[k]));
            }
        } else {
            assert!(near(at(&pixels, w, centre(outer)), page), "gone at once");
        }
        harness.server.state.motion.advance(TRAVEL);
        harness.step();
        assert_eq!(harness.server.state.ghosts.borrow().counts().1, 0, "ended");

        // The shell restores it: it grows out of the tile over 233 ms.
        harness.run_with_remote(move |_server| {
            shell.shell().activate(identifier);
            shell.roundtrip();
            std::mem::forget(shell);
        });
        harness.step();
        assert_eq!(
            harness.rect_of(1),
            Some(outer),
            "back in the layout at once"
        );
        let drawn = harness.server.state.motion.drawn(WindowId(1));
        if motion {
            assert_eq!(drawn, Some(fitted), "from the tile");
            harness.server.state.motion.advance(TRAVEL);
            harness.step();
        }
        assert_eq!(harness.server.state.motion.drawn(WindowId(1)), None);
        let (w, _, pixels) = frame_at_scale(&mut renderer, &harness.server.state, 1.0);
        assert!(near(at(&pixels, w, centre(outer)), green), "shown again");
    }
}

/// Red on the left, green above blue on the right, and a see-through decorated window
/// over the corner where they meet (at `rect`), with a blur region (blur.rs).
#[cfg(debug_assertions)]
fn blur_scene(rect: crate::layout::Rect, output: Option<(i32, i32)>) -> Harness {
    let mut harness = Harness::new();
    if let (Some(size), Some(o)) = (output, harness.server.state.output().cloned()) {
        crate::output::set_size(&o, size.into());
        harness.server.state.arrange();
    }
    harness
        .server
        .state
        .windows
        .layout
        .set_radius(crate::layout::shape::RADIUS);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut clients = Vec::new();
        for color in [0xff_c0_00_00u32, 0xff_00_c0_00, 0xff_00_00_c0] {
            let mut c = TestClient::connect(&socket);
            let mut w = c.create_window_without_commit();
            w.color = color;
            w.surface.commit();
            c.dispatch_until("configure", |e| e.configures >= 1);
            c.ack_and_commit(&w);
            clients.push((c, w));
        }
        // 1 | (2 over 3): the right half split into top and bottom.
        let (c, w, _d) = super::decorations::decorated(
            &socket,
            Some(wayland_protocols::xdg::decoration::zv1::client::zxdg_toplevel_decoration_v1::Mode::ServerSide),
        );
        server.on_server(move |h| {
            h.chord(&[ALT, F]);
            let id = crate::layout::WindowId(4);
            h.server.state.windows.layout.set_floating_rect(id, rect);
            h.server.state.arrange();
        });
        let mut c = c;
        c.roundtrip();
        c.ack_and_commit(&w);
        server.on_server(|h| {
            let surface = h
                .server
                .state
                .windows
                .by_id(crate::layout::WindowId(4))
                .and_then(|m| m.window.toplevel().map(|t| t.wl_surface().clone()))
                .expect("window 4");
            crate::blur::set_region(
                &surface,
                Some(crate::blur::Region {
                    rect: smithay::utils::Rectangle::new((0, 0).into(), (100, 100).into()),
                    radius: 13.0,
                }),
            );
        });
        std::mem::forget((clients, c, w));
    });
    for _ in 0..10 {
        harness.step();
    }
    harness
}

/// The blur (owner, 2026-12-12): what is behind a glass window is blurred with the
/// spec's spread (docs/design.md: blur 55), upright, and a still frame draws no pass.
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_blur`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_blur_softens_what_is_behind_a_glass_window() {
    let harness = blur_scene(crate::layout::Rect::new(150, 100, 500, 400), None);
    let state = &harness.server.state;
    let rect = state
        .windows
        .layout
        .rect_of(crate::layout::WindowId(4))
        .expect("floating");
    println!("glass window at {rect:?}");
    let mut gpu = renderer();
    let slots = render::output_elements(state, &mut gpu, 1.0)
        .iter()
        .filter(|e| matches!(e, render::OutputElement::Blur(_)))
        .count();
    println!("blur slots {slots}, passes {}", state.blur.borrow().passes);
    let surface = state
        .windows
        .by_id(crate::layout::WindowId(4))
        .and_then(|m| m.window.toplevel().map(|t| t.wl_surface().clone()))
        .expect("window 4");
    println!(
        "region {:?}, shape {:?}",
        crate::blur::region_of(&surface),
        state.windows.layout.shape(crate::layout::WindowId(4), 1.0)
    );
    let (w, _h, frame) = frame_at_scale(&mut gpu, state, 1.0);
    save_frame("blur.png", 1.0, &frame);
    let px = |x: usize, y: usize| {
        let i = (y * w + x) * 4;
        [frame[i], frame[i + 1], frame[i + 2]]
    };
    // The vertical edge at x = 400, half way down the window's client area.
    let y = 400;
    let red: Vec<f32> = (250..550).map(|x| px(x, y)[0] as f32).collect();
    let (left, right) = (red[0], red[red.len() - 1]);
    let at = |frac: f32| {
        let level = left + (right - left) * frac;
        red.iter()
            .position(|v| (*v - level) * (right - left).signum() >= 0.0)
            .unwrap_or(0) as f32
    };
    let spread = (at(0.8413) - at(0.1587)) / 2.0;
    println!("edge profile: left {left}, right {right}, sigma measured {spread:.1} px");
    // Upright: green above blue on the right.
    let (top, bottom) = (px(600, 150 + 34), px(600, 480));
    println!("right side: top {top:?}, bottom {bottom:?}");
    assert!(top[1] > top[2] && bottom[2] > bottom[1], "not flipped");
    assert!(left > right + 50.0, "red on the left");
    assert!(
        (spread - crate::blur::BLUR).abs() < crate::blur::BLUR * 0.25,
        "sigma {spread:.1} not within 25% of {}",
        crate::blur::BLUR
    );
    // A still frame: the cached blur, no new pass.
    let before = state.blur.borrow().passes;
    let _ = frame_at_scale(&mut gpu, state, 1.0);
    assert_eq!(
        state.blur.borrow().passes,
        before,
        "a still frame draws no pass"
    );
}

/// Glass with square corners (owner, 2027-01-02): still one blur, under the whole window to
/// its very corner. Blur is drawn only for a window with a shape, so a square one needs one.
/// Run: `cargo test -p sash-wm -- --ignored gpu_square_glass`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_square_glass_is_blurred_to_its_corner() {
    // Its lower left corner is 8 px left of the edge between red and blue at x 400.
    let rect = crate::layout::Rect::new(392, 330, 300, 240);
    let mut harness = blur_scene(rect, None);
    harness.server.state.windows.layout.set_radius(0);
    let state = &harness.server.state;
    let mut gpu = renderer();
    let slots = render::output_elements(state, &mut gpu, 1.0)
        .iter()
        .filter(|e| matches!(e, render::OutputElement::Blur(_)))
        .count();
    assert_eq!(slots, 1, "one blur");
    let (w, _, frame) = frame_at_scale(&mut gpu, state, 1.0);
    save_frame("blur-square.png", 1.0, &frame);
    let px = |x: i32, y: i32| {
        let i = (y as usize * w + x as usize) * 4;
        [frame[i], frame[i + 1], frame[i + 2]].map(i32::from)
    };
    // The first pixel inside the outline, in the corner, and one well up the same side.
    let (x, y) = (rect.x + 1, rect.bottom() - 2);
    let (corner, side) = (px(x, y), px(x, y - 60));
    println!(
        "outside {:?}, corner {corner:?}, side {side:?}",
        px(x - 3, y)
    );
    for (k, (a, b)) in corner.into_iter().zip(side).enumerate() {
        assert!(
            (a - b).abs() <= 6,
            "channel {k}: {corner:?} against {side:?}"
        );
    }
    // Blue from the other side of the edge has reached it, which only a blur does.
    assert!(corner[2] > px(x - 3, y)[2] + 20, "blurred: {corner:?}");
}

/// A renderer built again (after a lost context) draws a still panel's glass anew: the kept
/// textures were the old context's, and the glass was black until something moved below it.
/// Run: `cargo test -p sash-wm -- --ignored gpu_glass_after`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_glass_after_a_new_renderer() {
    let harness = blur_scene(
        crate::layout::Rect::new(200, 100, 1200, 800),
        Some((1600, 1000)),
    );
    let state = &harness.server.state;
    let (_, _, before) = frame_at_scale(&mut renderer(), state, 1.0);
    let (_, _, after) = frame_at_scale(&mut renderer(), state, 1.0);
    assert!(before == after, "the same picture from another renderer");
}

/// The blur strength setting (glass.blur, owner 2026-12-12), on a 1600 x 1000 output
/// with a wide window (the red edge at x = 800; the row at y = 300, in the green
/// tile): up to 55 the measured spread is within 25%; no stop is sharper than the
/// one before; 89 is blurrier than 55
/// (less contrast 89 px either side of the edge, found where the profile is half way). Past about 60 the spread of a step
/// no longer reads as a Gaussian sigma (gpu_blur_fit), so 89 is not measured as 89.
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_blur_follows`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_blur_follows_the_strength_setting() {
    let mut harness = blur_scene(
        crate::layout::Rect::new(200, 100, 1200, 800),
        Some((1600, 1000)),
    );
    let mut gpu = renderer();
    let mut contrast = Vec::new();
    for strength in [13u32, 21, 34, 55, 89] {
        harness.server.state.settings.values.blur = strength;
        let state = &harness.server.state;
        state.blur.borrow_mut().invalidate();
        let (w, _h, frame) = frame_at_scale(&mut gpu, state, 1.0);
        let red: Vec<f32> = (300..1300)
            .map(|x| frame[(300 * w + x) * 4] as f32)
            .collect();
        let (left, right) = (red[0], red[red.len() - 1]);
        let at = |frac: f32| {
            let level = left + (right - left) * frac;
            red.iter()
                .position(|v| (*v - level) * (right - left).signum() >= 0.0)
                .unwrap_or(0) as f32
        };
        let spread = (at(0.8413) - at(0.1587)) / 2.0;
        // The edge where the profile is half way, then 89 px either side of it.
        let edge = at(0.5) as usize;
        let near = red[edge.saturating_sub(89)] - red[(edge + 89).min(red.len() - 1)];
        println!(
            "strength {strength}: left {left}, right {right}, sigma measured {spread:.1} px, \
             contrast 89 px either side {near}"
        );
        if strength <= 55 {
            assert!(
                (spread - strength as f32).abs() < strength as f32 * 0.25 + 1.0,
                "sigma {spread:.1} not within 25% of {strength}"
            );
        }
        contrast.push(near);
    }
    // 89 px out, the small blurs leave the full contrast; from 55 on it falls.
    assert!(
        contrast.windows(2).all(|w| w[1] <= w[0]) && contrast[4] < contrast[3],
        "no stop is sharper than the one before, 89 blurrier than 55: {contrast:?}"
    );
}

/// The fit of `blur::passes_for`: the measured spread of a step for each number of
/// levels and tap offset (prints a table; asserts nothing).
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_blur_fit`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_blur_fit() {
    let harness = blur_scene(
        crate::layout::Rect::new(200, 100, 1200, 800),
        Some((1600, 1000)),
    );
    let state = &harness.server.state;
    let mut gpu = renderer();
    for levels in 3..=7usize {
        for offset in [0.5f32, 1.0, 1.5, 2.0, 3.0, 4.0] {
            crate::blur::PASSES_FOR_TESTS.with(|c| c.set(Some((levels, offset))));
            state.blur.borrow_mut().invalidate();
            let (w, _h, frame) = frame_at_scale(&mut gpu, state, 1.0);
            let red: Vec<f32> = (300..1300)
                .map(|x| frame[(300 * w + x) * 4] as f32)
                .collect();
            let (left, right) = (red[0], red[red.len() - 1]);
            let at = |frac: f32| {
                let level = left + (right - left) * frac;
                red.iter()
                    .position(|v| (*v - level) * (right - left).signum() >= 0.0)
                    .unwrap_or(0) as f32
            };
            let spread = (at(0.8413) - at(0.1587)) / 2.0;
            println!(
                "fit levels {levels} offset {offset}: sigma {spread:.1} (left {left}, right {right})"
            );
        }
    }
    crate::blur::PASSES_FOR_TESTS.with(|c| c.set(None));
}

/// What the blur costs (owner, 2026-12-12: measured for frame time): a full frame at
/// 5120x1440 and 3440x1440 with ten windows with bars, the top one a launcher-sized
/// (987 x 885) glass window: no blur; the blur kept (nothing moved below); the blur
/// drawn again every frame (something moving below it, the worst case).
/// Run: `cargo test --release -p sash-wm -- --ignored --nocapture gpu_blur_cost`.
#[test]
#[ignore = "needs a GPU"]
fn gpu_blur_cost() {
    let mut renderer = renderer();
    for (w, h) in [(5120, 1440), (3440, 1440)] {
        let size: Size<i32, smithay::utils::Physical> = (w, h).into();
        let mut target: GlesTexture = renderer
            .create_buffer(Fourcc::Abgr8888, (w, h).into())
            .expect("offscreen buffer");
        let mut harness = Harness::new();
        harness
            .server
            .state
            .windows
            .layout
            .set_radius(crate::layout::shape::RADIUS);
        ten_floating_on(&mut harness, true, (w, h));
        if let Some(output) = harness.server.state.output().cloned() {
            crate::output::set_size(&output, (w, h).into());
        }
        let top = crate::layout::WindowId(10);
        harness.server.state.windows.layout.set_floating_rect(
            top,
            crate::layout::Rect::new((w - 987) / 2, (h - 885) / 2, 987, 885),
        );
        harness.server.state.arrange();
        for _ in 0..5 {
            harness.step();
        }
        let surface = harness
            .server
            .state
            .windows
            .by_id(top)
            .and_then(|m| m.window.toplevel().map(|t| t.wl_surface().clone()))
            .expect("window 10");
        for case in [
            "no blur",
            "blur kept",
            "blur drawn every frame",
            "blur drawn every frame, strength 89",
        ] {
            let strength = if case.ends_with("89") { 89 } else { 55 };
            harness.server.state.settings.values.blur = strength;
            crate::blur::set_region(
                &surface,
                (case != "no blur").then_some(crate::blur::Region {
                    rect: smithay::utils::Rectangle::new((0, 0).into(), (100, 100).into()),
                    radius: 13.0,
                }),
            );
            let mut times = Vec::new();
            for _ in 0..300 {
                if case.starts_with("blur drawn every frame") {
                    harness.server.state.blur.borrow_mut().invalidate();
                }
                let start = Instant::now();
                let elements = render::output_elements(&harness.server.state, &mut renderer, 1.0);
                let mut framebuffer = renderer.bind(&mut target).expect("bind");
                let mut damage = OutputDamageTracker::new(size, 1.0, Transform::Normal);
                let result = damage
                    .render_output(
                        &mut renderer,
                        &mut framebuffer,
                        0,
                        &elements,
                        sash_theme::Theme::DARK.page.rgba_f32(),
                    )
                    .expect("render");
                result.sync.wait().expect("GPU done");
                times.push(start.elapsed());
            }
            percentiles(&format!("{w}x{h}, full frame, 10 windows, {case}"), times);
            println!(
                "  blur passes so far: {}",
                harness.server.state.blur.borrow().passes
            );
        }
    }
}

/// The blur's memory (optimisation pass, 2026-12-20): a glass window changing size every
/// frame (a popover opening, a window being resized) draws into the textures it has
/// while they hold the new sizes, instead of allocating new ones each frame; the
/// picture is the same as with fresh textures; and when nothing asks for blur any more,
/// every texture (the scratch included) is let go.
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_blur_reuses`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_blur_reuses_its_textures_while_a_glass_window_changes_size() {
    let mut harness = blur_scene(crate::layout::Rect::new(150, 100, 400, 300), None);
    let mut gpu = renderer();
    let _ = frame_at_scale(&mut gpu, &harness.server.state, 1.0);
    let (made, bytes) = {
        let cache = harness.server.state.blur.borrow();
        (cache.textures_made, cache.bytes_made)
    };
    println!(
        "first frame: {made} textures, {bytes} bytes made, {} held",
        harness.server.state.blur.borrow().bytes_held()
    );
    // 40 frames, 3 px wider and 2 px taller each (an opening popover).
    let frames = 40;
    for i in 1..=frames {
        harness.server.state.windows.layout.set_floating_rect(
            crate::layout::WindowId(4),
            crate::layout::Rect::new(150, 100, 400 + 3 * i, 300 + 2 * i),
        );
        harness.server.state.arrange();
        let _ = frame_at_scale(&mut gpu, &harness.server.state, 1.0);
    }
    let cache = harness.server.state.blur.borrow();
    let (made_after, passes) = (cache.textures_made - made, cache.passes);
    println!(
        "{frames} frames changing size: {made_after} textures ({} bytes) made, {passes} passes, \
         {} bytes held",
        cache.bytes_made - bytes,
        cache.bytes_held()
    );
    assert!(
        passes > frames as u64,
        "the blur was drawn again each frame"
    );
    // Each level crosses a bucket only a few times over 120 px (it was one set of
    // textures per frame: 280 for the 6 levels and the result).
    assert!(
        made_after <= 4 * 7,
        "{made_after} textures made in {frames} frames"
    );
    drop(cache);
    // The same picture as with textures made for this size.
    let (w, _, reused) = frame_at_scale(&mut gpu, &harness.server.state, 1.0);
    *harness.server.state.blur.borrow_mut() = crate::blur::Cache::default();
    let (_, _, fresh) = frame_at_scale(&mut gpu, &harness.server.state, 1.0);
    let worst = reused
        .iter()
        .zip(&fresh)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0);
    println!("reused against fresh textures: largest difference {worst} (width {w})");
    assert!(worst <= 1, "the reused textures draw the same picture");
    // No glass any more: every texture goes.
    let surface = harness
        .server
        .state
        .windows
        .by_id(crate::layout::WindowId(4))
        .and_then(|m| m.window.toplevel().map(|t| t.wl_surface().clone()))
        .expect("window 4");
    crate::blur::set_region(&surface, None);
    let _ = frame_at_scale(&mut gpu, &harness.server.state, 1.0);
    let cache = harness.server.state.blur.borrow();
    assert_eq!(
        (cache.entries(), cache.bytes_held()),
        (0, 0),
        "nothing held once nothing asks for blur"
    );
}

/// Two outputs (optimisation pass, 2026-12-20): drawing an output with no glass on it
/// keeps the other output's blur (it was let go and drawn again on the next frame of
/// its own output, every frame, while both outputs drew), and a picture of one window
/// keeps the output's other blurs.
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_blur_keeps`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_blur_keeps_each_outputs_blur() {
    let mut harness = blur_scene(crate::layout::Rect::new(150, 100, 400, 300), None);
    harness.add_output("TEST-2", (1600, 1000), 1.0);
    let mut gpu = renderer();
    let draw = |gpu: &mut GlesRenderer, harness: &Harness, m: usize| {
        let _ = render::monitor_elements(&harness.server.state, gpu, m, 1.0);
    };
    draw(&mut gpu, &harness, 0);
    let first = harness.server.state.blur.borrow().passes;
    assert!(first >= 1, "the glass window is blurred");
    for _ in 0..10 {
        draw(&mut gpu, &harness, 1);
        draw(&mut gpu, &harness, 0);
    }
    let cache = harness.server.state.blur.borrow();
    println!(
        "passes after 10 frames of both outputs: {} (first frame {first}), {} kept",
        cache.passes,
        cache.entries()
    );
    assert_eq!(cache.passes, first, "a still desktop draws no pass");
    assert_eq!(cache.entries(), 1);
}

/// The scratch shared by outputs (optimisation pass, 2026-12-20): a frame drawn with a
/// scratch larger than the output (grown for a larger output) is the same picture.
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_blur_larger`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_blur_larger_scratch_draws_the_same_picture() {
    let harness = blur_scene(crate::layout::Rect::new(150, 100, 400, 300), None);
    let state = &harness.server.state;
    let mut gpu = renderer();
    let (_, _, exact) = frame_at_scale(&mut gpu, state, 1.0);
    state
        .blur
        .borrow_mut()
        .grow_scratch_for_tests(&mut gpu, (1931, 1277).into());
    state.blur.borrow_mut().invalidate();
    let before = state.blur.borrow().passes;
    let (_, _, larger) = frame_at_scale(&mut gpu, state, 1.0);
    assert!(state.blur.borrow().passes > before, "drawn again");
    let worst = exact
        .iter()
        .zip(&larger)
        .map(|(a, b)| a.abs_diff(*b))
        .max()
        .unwrap_or(0);
    println!("larger scratch against exact: largest difference {worst}");
    assert!(worst <= 1, "the same picture");
}

/// The session lock (session_lock.rs): a frame drawn while the lock is active shows the
/// lock surface only. A red window, a green exclusive overlay and a client cursor image
/// are on screen; after the lock request no pixel of theirs is left: before the lock
/// surface draws (the clear colour), and after it (its colour everywhere). Run:
/// `cargo test -p sash-wm -- --ignored gpu_lock`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_lock_shows_nothing_of_the_session() {
    use crate::tests::client::layer::LayerSpec;
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
    };
    const WINDOW: u32 = 0xff_ff_00_00;
    const LOCK: u32 = 0xff_00_00_ff;
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    let (lock_tx, lock_rx) = std::sync::mpsc::channel::<()>();
    let (draw_tx, draw_rx) = std::sync::mpsc::channel::<()>();
    let client = std::thread::spawn(move || {
        let mut c = TestClient::connect(&socket);
        let mut w = c.create_window_without_commit();
        w.color = WINDOW;
        w.surface.commit();
        c.dispatch_until("configure", |e| e.configures >= 1);
        c.ack_and_commit(&w);
        let mut locker = TestClient::from_connection(
            wayland_client::Connection::from_socket(shell).expect("connection"),
        );
        let _overlay = locker.map_layer(&LayerSpec::centered(
            Layer::Overlay,
            (200, 100),
            KeyboardInteractivity::None,
        ));
        lock_rx.recv().unwrap();
        let lock = locker.lock();
        draw_rx.recv().unwrap();
        let s = locker.lock_surface(&lock);
        locker.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
        locker.draw_lock_surface(&s, None, LOCK);
        std::mem::forget((c, locker));
    });
    for _ in 0..30 {
        harness.step();
    }
    let mut renderer = renderer();
    let count = |pixels: &[u8], rgb: [u8; 3]| {
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[..3] == rgb)
            .count()
    };
    let before = frame_with_cursor(&mut renderer, &harness.server.state);
    assert!(
        count(&before, [255, 0, 0]) > 10_000,
        "the window is drawn before the lock"
    );
    lock_tx.send(()).unwrap();
    harness.run_until("the lock asked for", |h| {
        h.server.state.session_lock.active()
    });
    let pending = frame_with_cursor(&mut renderer, &harness.server.state);
    assert_eq!(
        count(&pending, [255, 0, 0]),
        0,
        "the window is drawn while locking"
    );
    assert_eq!(
        count(&pending, [0x20, 0x40, 0x60]),
        0,
        "the overlay is drawn"
    );
    draw_tx.send(()).unwrap();
    // Served until the client is done (a fixed number of steps raced it).
    harness.run_until("the client done", |_| client.is_finished());
    client.join().unwrap();
    harness.run_until("locked", |h| h.server.state.lock_state_name() == "locked");
    let locked = frame_with_cursor(&mut renderer, &harness.server.state);
    assert_eq!(count(&locked, [255, 0, 0]), 0);
    assert_eq!(
        count(&locked, [0, 0, 255]),
        800 * 600,
        "the lock surface fills the output"
    );
}

/// With animations on (owner, 2026-12-14), through the real drawing: the session stays
/// drawn while the lock screen has no picture; it drops in from the top (the session
/// below it) and the frame of the drop does not count as the locked scene; in place
/// only the lock shows; unlocked, its last picture rises off the top over the live
/// session. `cargo test -p sash-wm -- --ignored gpu_lock`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_lock_drops_in_and_rises_off() {
    use crate::motion::TRAVEL;
    use crate::session_lock::Arrival;
    const WINDOW: u32 = 0xff_ff_00_00;
    const LOCK: u32 = 0xff_00_00_ff;
    let mut harness = Harness::new();
    let shell = harness.server.state.privileged_connection_for_tests();
    let socket = harness.socket_path();
    let (lock_tx, lock_rx) = std::sync::mpsc::channel::<()>();
    let (draw_tx, draw_rx) = std::sync::mpsc::channel::<()>();
    let (unlock_tx, unlock_rx) = std::sync::mpsc::channel::<()>();
    let client = std::thread::spawn(move || {
        let mut c = TestClient::connect(&socket);
        let mut w = c.create_window_without_commit();
        w.color = WINDOW;
        w.surface.commit();
        c.dispatch_until("configure", |e| e.configures >= 1);
        c.ack_and_commit(&w);
        let mut locker = TestClient::from_connection(
            wayland_client::Connection::from_socket(shell).expect("connection"),
        );
        lock_rx.recv().unwrap();
        let lock = locker.lock();
        draw_rx.recv().unwrap();
        let s = locker.lock_surface(&lock);
        locker.dispatch_until("a configure", |e| !e.lock.configures.is_empty());
        locker.draw_lock_surface(&s, None, LOCK);
        locker.dispatch_until("locked", |e| e.lock.locked.values().any(|l| *l));
        unlock_rx.recv().unwrap();
        lock.unlock_and_destroy();
        locker.roundtrip();
        std::mem::forget((c, locker));
    });
    let steps = |h: &mut Harness| {
        for _ in 0..30 {
            h.step();
        }
    };
    steps(&mut harness);
    let mut renderer = renderer();
    let count = |pixels: &[u8], rgb: [u8; 3]| {
        pixels
            .as_chunks::<4>()
            .0
            .iter()
            .filter(|p| p[..3] == rgb)
            .count()
    };
    // Rows (of 800) holding any of `rgb`.
    let rows = |pixels: &[u8], rgb: [u8; 3]| {
        (0..600)
            .filter(|y| {
                pixels[y * 800 * 4..(y + 1) * 800 * 4]
                    .as_chunks::<4>()
                    .0
                    .iter()
                    .any(|p| p[..3] == rgb)
            })
            .collect::<Vec<usize>>()
    };
    let (red, blue) = ([255, 0, 0], [0, 0, 255]);
    harness.run_until("the window", |h| h.rect_of(1).is_some());
    steps(&mut harness);
    // Motion on once the window is open (its own opening is not what is tested).
    harness.server.state.motion.set_enabled(true);
    harness.server.state.motion.freeze_clock();
    lock_tx.send(()).unwrap();
    harness.run_until("the lock asked for", |h| {
        h.server.state.session_lock.active()
    });
    steps(&mut harness);
    let state = &harness.server.state;
    assert_eq!(state.lock_arrival(), Arrival::Waiting);
    let waiting = frame_with_cursor(&mut renderer, state);
    assert!(
        count(&waiting, red) > 10_000,
        "the session stays while waiting"
    );
    assert!(!state.take_lock_drawn(), "not the locked scene");

    draw_tx.send(()).unwrap();
    harness.run_until("the drop", |h| {
        matches!(h.server.state.lock_arrival(), Arrival::Dropping(_))
    });
    harness.server.state.motion.advance(TRAVEL / 2);
    harness.step();
    let state = &harness.server.state;
    let dropping = frame_with_cursor(&mut renderer, state);
    let lock_rows = rows(&dropping, blue);
    assert!(
        !lock_rows.is_empty() && lock_rows[0] == 0 && lock_rows.len() < 600,
        "the lock comes down from the top: {} rows",
        lock_rows.len()
    );
    let window_rows = rows(&dropping, red);
    assert!(
        !window_rows.is_empty() && window_rows[0] > *lock_rows.last().unwrap(),
        "the session under it"
    );
    assert!(!state.take_lock_drawn(), "a drop is not the locked scene");
    assert_eq!(state.lock_state_name(), "pending");

    harness.server.state.motion.advance(TRAVEL);
    harness.run_until("locked", |h| h.server.state.lock_state_name() == "locked");
    let state = &harness.server.state;
    let locked = frame_with_cursor(&mut renderer, state);
    assert_eq!(count(&locked, red), 0);
    assert_eq!(count(&locked, blue), 800 * 600, "only the lock");

    unlock_tx.send(()).unwrap();
    harness.run_until("the client done", |_| client.is_finished());
    client.join().unwrap();
    harness.run_until("unlocked", |h| {
        h.server.state.lock_state_name() == "unlocked"
    });
    harness.server.state.motion.advance(TRAVEL / 2);
    harness.step();
    let state = &harness.server.state;
    let rising = frame_with_cursor(&mut renderer, state);
    let lock_rows = rows(&rising, blue);
    assert!(
        !lock_rows.is_empty() && lock_rows[0] == 0 && lock_rows.len() < 600,
        "the lock rises off the top: {} rows",
        lock_rows.len()
    );
    assert!(count(&rising, red) > 0, "the session under it");
    harness.server.state.motion.advance(TRAVEL);
    harness.step();
    let state = &harness.server.state;
    let after = frame_with_cursor(&mut renderer, state);
    assert_eq!(count(&after, blue), 0, "gone");
    assert!(count(&after, red) > 10_000);
}

/// The window switcher's previews (owner, 2026-12-15): three windows drawn by sash-wm
/// into the rectangles the shell reports on its panel, scaled, rounded at the corners
/// (radius 8) and live (a new buffer shows at once). A real frame through the GPU.
/// Run: `cargo test -p sash-wm -- --ignored gpu_switcher`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_switcher_previews() {
    use super::client::layer::LayerSpec;
    use super::harness::keys::TAB;
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
    };
    let mut renderer = renderer();
    let mut harness = Harness::new();
    harness.server.state.dim = false;
    let socket = harness.socket_path();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(crate::trust::Role::Shell);
    let kept = harness.run_with_remote(move |server| {
        let mut shell = TestClient::from_connection(
            wayland_client::Connection::from_socket(shell).expect("connection"),
        );
        let mut windows = Vec::new();
        for color in COLORS {
            let mut c = TestClient::connect(&socket);
            let mut w = c.create_window_without_commit();
            w.color = color;
            w.surface.commit();
            c.dispatch_until("configure", |e| e.configures >= 1);
            c.ack_and_commit(&w);
            server.pointer_over_focused();
            windows.push((c, w));
        }
        for (c, _) in &mut windows {
            c.roundtrip();
        }
        // The panel: 500 x 200 centred on 800 x 600, at (150, 200).
        let panel = shell.map_layer(&LayerSpec::centered(
            Layer::Overlay,
            (500, 200),
            KeyboardInteractivity::None,
        ));
        server.on_server(|h| {
            h.pointer_to(790.0, 590.0);
            h.key(ALT, KeyState::Pressed);
            h.chord(&[TAB]);
            h.server.state.switcher_reveal_now();
        });
        shell.dispatch_until("shown", |e| !e.shell.switcher_shown.is_empty());
        let rects: Vec<u8> = [20, 20, 100, 100, 140, 20, 100, 100, 260, 20, 100, 100]
            .iter()
            .flat_map(|v: &i32| v.to_ne_bytes())
            .collect();
        shell.shell().set_switcher_previews(&panel.surface, rects);
        shell.roundtrip();
        (shell, panel, windows)
    });
    for _ in 0..5 {
        harness.step();
    }
    let frame = frame_with_cursor(&mut renderer, &harness.server.state);
    let at = |pixels: &[u8], x: usize, y: usize| {
        let i = (y * 800 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    let rgb = |c: u32| {
        let [b, g, r, _] = c.to_le_bytes();
        [r, g, b]
    };
    let panel = [0x20, 0x40, 0x60];
    // The order is most recent first: 3, 2, 1.
    let order = [COLORS[2], COLORS[1], COLORS[0]];
    for (i, colour) in order.iter().enumerate() {
        let x = 150 + 20 + 120 * i;
        assert_eq!(at(&frame, x + 50, 270), rgb(*colour), "preview {i}");
        assert_eq!(
            at(&frame, x + 2, 223),
            rgb(*colour),
            "preview {i}: left edge"
        );
        assert_eq!(
            at(&frame, x - 1, 270),
            panel,
            "preview {i}: not beyond the left"
        );
        assert_eq!(
            at(&frame, x + 100, 270),
            panel,
            "preview {i}: not beyond the right"
        );
        assert_eq!(
            at(&frame, x, 220),
            panel,
            "preview {i}: the corner is rounded"
        );
        assert_eq!(at(&frame, x + 50, 320), panel, "preview {i}: not below");
    }
    // Live: the first window draws white; its preview (the third) follows.
    let kept = harness.run_with_remote(move |_server| {
        let (shell, panel, mut windows) = kept;
        let (c, w) = &mut windows[0];
        w.color = 0xff_ff_ff_ff;
        c.ack_and_commit(w);
        (shell, panel, windows)
    });
    for _ in 0..5 {
        harness.step();
    }
    let frame = frame_with_cursor(&mut renderer, &harness.server.state);
    assert_eq!(
        at(&frame, 150 + 20 + 240 + 50, 270),
        [255, 255, 255],
        "live"
    );
    assert_eq!(
        at(&frame, 150 + 20 + 50, 270),
        rgb(COLORS[2]),
        "the others stay"
    );
    std::mem::forget(kept);
}

/// The screenshot tool (owner, 2026-12-16): the time to draw the whole screen
/// offscreen and read it back, and to put it in a sealed memfd, at 5120x1440 with ten
/// tiles; and a window shot (the focused tile alone). The picture has the screen's
/// size and the window's corners are transparent.
/// Run: `cargo test --release -p sash-wm -- --ignored --nocapture gpu_screenshot_cost`.
#[test]
#[ignore = "needs a GPU"]
fn gpu_screenshot_cost() {
    use crate::{render::Shot, screenshot};
    let mut renderer = renderer();
    let (w, h) = (5120, 1440);
    let size: Size<i32, smithay::utils::Physical> = (w, h).into();
    let mut harness = Harness::new();
    harness
        .server
        .state
        .windows
        .layout
        .set_gaps(crate::layout::gaps::Gaps::DEFAULT);
    ten_tiled_on(&mut harness, (w, h));
    harness
        .server
        .state
        .windows
        .layout
        .set_radius(crate::layout::shape::RADIUS);
    let state = &harness.server.state;
    let whole = crate::layout::Rect::new(0, 0, w, h);
    let (mut draw, mut seal, mut window) = (Vec::new(), Vec::new(), Vec::new());
    for _ in 0..60 {
        let start = Instant::now();
        let picture =
            screenshot::take(&mut renderer, state, size, Shot::Screen, whole).expect("the screen");
        draw.push(start.elapsed());
        assert_eq!((picture.width, picture.height), (w, h));
        assert_eq!(picture.pixels.len(), (w * h * 4) as usize);
        let start = Instant::now();
        let fd = screenshot::sealed_memfd(&picture.pixels).expect("memfd");
        seal.push(start.elapsed());
        drop(fd);
    }
    let focused = state.windows.layout.focused().expect("a focused tile");
    let rect = state
        .window_shot_rect(focused, size)
        .expect("its rectangle");
    for _ in 0..60 {
        let start = Instant::now();
        let picture = screenshot::take(&mut renderer, state, size, Shot::Window(focused), rect)
            .expect("the window");
        window.push(start.elapsed());
        assert_eq!((picture.width, picture.height), (rect.w, rect.h));
        // The rounded corner is transparent: nothing but the window is in it.
        assert_eq!(picture.pixels[3], 0, "the corner is see-through");
    }
    percentiles("5120x1440, 10 tiles, screen: draw and read back", draw);
    percentiles("5120x1440, screen: into a sealed memfd (29.5 MB)", seal);
    percentiles(
        &format!(
            "5120x1440, focused window {}x{}: draw and read back",
            rect.w, rect.h
        ),
        window,
    );
}

/// The workspace switcher's cards (owner, 2026-12-16; step W3): each workspace's windows
/// drawn by sash-wm in their places, scaled to the card the shell reports; a hidden
/// workspace's window shows its last picture; an empty card shows the panel. A real
/// frame through the GPU. Run: `cargo test -p sash-wm -- --ignored gpu_workspace`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_workspace_switcher_cards() {
    use super::client::layer::LayerSpec;
    use super::harness::keys::{SHIFT, SUPER, TAB, TWO};
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
    };
    let mut renderer = renderer();
    let mut harness = Harness::new();
    harness.server.state.dim = false;
    let socket = harness.socket_path();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(crate::trust::Role::Shell);
    let kept = harness.run_with_remote(move |server| {
        let mut shell = TestClient::from_connection(
            wayland_client::Connection::from_socket(shell).expect("connection"),
        );
        let mut windows = Vec::new();
        for color in COLORS {
            let mut c = TestClient::connect(&socket);
            let mut w = c.create_window_without_commit();
            w.color = color;
            w.surface.commit();
            c.dispatch_until("configure", |e| e.configures >= 1);
            c.ack_and_commit(&w);
            server.pointer_over_focused();
            windows.push((c, w));
        }
        for (c, _) in &mut windows {
            c.roundtrip();
        }
        // The third window to workspace 2; the first two tile workspace 1 (halves).
        server.on_server(|h| {
            h.server.state.focus_window(crate::layout::WindowId(3));
            h.chord(&[ALT, SHIFT, TWO]);
        });
        for (c, w) in &mut windows {
            c.roundtrip();
            c.ack_and_commit(w);
        }
        // The panel: 680 x 200 centred on 800 x 600, at (60, 200).
        let panel = shell.map_layer(&LayerSpec::centered(
            Layer::Overlay,
            (680, 200),
            KeyboardInteractivity::None,
        ));
        server.on_server(|h| {
            h.pointer_to(790.0, 590.0);
            h.key(SUPER, KeyState::Pressed);
            h.chord(&[TAB]);
            h.server.state.workspace_switcher_reveal_now();
        });
        shell.dispatch_until("shown", |e| !e.shell.ws_shown.is_empty());
        // Cards of 200 x 150 (the screen's shape at a quarter).
        let rects: Vec<u8> = [20, 20, 200, 150, 240, 20, 200, 150, 460, 20, 200, 150]
            .iter()
            .flat_map(|v: &i32| v.to_ne_bytes())
            .collect();
        shell.shell().set_workspace_previews(&panel.surface, rects);
        shell.roundtrip();
        (shell, panel, windows)
    });
    for _ in 0..5 {
        harness.step();
    }
    let frame = frame_with_cursor(&mut renderer, &harness.server.state);
    let at = |x: usize, y: usize| {
        let i = (y * 800 + x) * 4;
        [frame[i], frame[i + 1], frame[i + 2]]
    };
    let rgb = |c: u32| {
        let [b, g, r, _] = c.to_le_bytes();
        [r, g, b]
    };
    let panel = [0x20, 0x40, 0x60];
    let (x0, y0) = (60 + 20, 200 + 20);
    // Workspace 1: the first window on the left half of its card, the second right.
    assert_eq!(at(x0 + 50, y0 + 75), rgb(COLORS[0]), "card 1, left");
    assert_eq!(at(x0 + 150, y0 + 75), rgb(COLORS[1]), "card 1, right");
    assert_eq!(at(x0 - 2, y0 + 75), panel, "not beyond the card");
    // Workspace 2 (hidden): its window's last picture fills its card.
    assert_eq!(at(x0 + 220 + 100, y0 + 75), rgb(COLORS[2]), "card 2");
    // The harness has no gaps: the tile fills the card but its rounded corner (3).
    assert_eq!(at(x0 + 220, y0), panel, "the rounded corner");
    assert_eq!(
        at(x0 + 220 + 2, y0 + 2),
        rgb(COLORS[2]),
        "inside the corner"
    );
    // The empty one at the end: nothing on it.
    assert_eq!(at(x0 + 440 + 100, y0 + 75), panel, "card 3 is empty");
    std::mem::forget(kept);
}

/// The dock menu's window pictures (owner, 2026-12-18; mockup 52): sash-wm draws the
/// named window's live picture under the shell's surface, in the rectangle it answered
/// with (menu_preview_placed), and nothing around it; clear_menu_previews takes it
/// away. Two tiled windows (red left, green right) under a clear shell surface; the
/// red window's picture in a slot over the green one.
/// Run: `cargo test -p sash-wm -- --ignored gpu_menu_preview`.
#[cfg(debug_assertions)] // frame_at_scale is debug-only
#[test]
#[ignore = "needs a GPU"]
fn gpu_menu_preview_draws_the_window_where_it_said() {
    use super::client::layer::LayerSpec;
    use wayland_client::Connection;
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
    };
    let mut harness = Harness::new();
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(crate::trust::Role::Shell);
    let socket = harness.socket_path();
    let (mut shell, panel, placed) = harness.run_with_remote(move |_| {
        let mut clients = Vec::new();
        for (title, color) in [("red", COLORS[0]), ("green", COLORS[1])] {
            let mut c = TestClient::connect(&socket);
            let mut w = c.create_window_without_commit();
            w.color = color;
            w.toplevel.set_title(title.into());
            w.surface.commit();
            c.dispatch_until("configure", |e| e.configures >= 1);
            c.ack_and_commit(&w);
            clients.push((c, w));
        }
        for (c, w) in &mut clients {
            c.roundtrip();
            c.ack_and_commit(w);
        }
        std::mem::forget(clients);
        let mut shell =
            TestClient::from_connection(Connection::from_socket(stream).expect("connection"));
        // Centred 233 x 300 on 800 x 600: (283, 150).
        let panel = shell.map_layer(&LayerSpec::centered(
            Layer::Top,
            (233, 300),
            KeyboardInteractivity::None,
        ));
        shell.commit_layer_clear(&panel);
        shell.dispatch_until("the red window listed", |e| {
            e.shell.identifier("red").is_some()
        });
        let red = shell.events.shell.identifier("red").unwrap();
        shell
            .shell()
            .set_menu_preview(&panel.surface, red, 130, 10, 89, 55);
        shell.dispatch_until("placed", |e| !e.shell.menu_placed.is_empty());
        let placed = shell.events.shell.menu_placed[0].clone();
        (shell, panel, placed)
    });
    for _ in 0..10 {
        harness.step();
    }
    let (_, x, y, w, h) = placed;
    assert!(w > 0 && h > 0 && w <= 89 && h <= 55, "fitted into the slot");
    let mut gpu = renderer();
    let (fw, _, frame) = frame_at_scale(&mut gpu, &harness.server.state, 1.0);
    let at = |frame: &[u8], x: i32, y: i32| {
        let i = (y as usize * fw + x as usize) * 4;
        (frame[i], frame[i + 1], frame[i + 2])
    };
    let red = |(r, g, _): (u8, u8, u8)| r > g;
    let green = |(r, g, _): (u8, u8, u8)| g > r;
    // On the output: the panel's origin plus the placed rectangle.
    let (cx, cy) = (283 + x + w / 2, 150 + y + h / 2);
    let picture = at(&frame, cx, cy);
    assert!(red(picture), "the red window's picture: {picture:?}");
    // In the slot but outside the picture (it is taller than wide): the green window.
    let beside = at(&frame, 283 + 130 + 2, cy);
    assert!(x > 132, "the picture is narrower than its slot");
    assert!(green(beside), "nothing drawn beside it: {beside:?}");
    // Cleared: the green window again.
    harness.run_with_remote(move |_| {
        shell.shell().clear_menu_previews();
        shell.roundtrip();
        std::mem::forget((shell, panel));
    });
    for _ in 0..10 {
        harness.step();
    }
    let (_, _, frame) = frame_at_scale(&mut gpu, &harness.server.state, 1.0);
    let after = at(&frame, cx, cy);
    assert!(green(after), "taken away: {after:?}");
}

/// The picture of a window whose app fills its bar has the bar too: sash-wm's tone behind
/// the app's row and, on a window with them, the three buttons over it. The app's surface
/// is clear here, so what shows in the row is sash-wm's own; below it, what is under the
/// picture. The Terminal's too: a tone of its own, its slim row in a tile, the
/// administrator's red with the glyphs that are read on it.
/// Run: `cargo test -p sash-wm -- --ignored gpu_a_preview_has_the_apps_bar`.
#[cfg(debug_assertions)] // frame_at_scale is debug-only
#[test]
#[ignore = "needs a GPU"]
fn gpu_a_preview_has_the_apps_bar() {
    let red = sash_theme::Theme::DARK.terminal().admin;
    let sheet = sash_theme::Theme::LIGHT.terminal().sheet.at(100);
    preview_has_the_bar(true, None, false);
    preview_has_the_bar(true, Some(red), false);
    preview_has_the_bar(false, None, false);
    preview_has_the_bar(false, Some(red), false);
    // Its row is text in this tile; the tone is still what is behind it.
    preview_has_the_bar(false, Some(sheet), true);
}

#[cfg(debug_assertions)]
fn preview_has_the_bar(floating: bool, tone: Option<sash_theme::Color>, content: bool) {
    use super::client::layer::LayerSpec;
    use crate::layout::WindowId;
    use wayland_client::Connection;
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
    };
    let mut harness = Harness::new();
    let own = super::window_bar::app(&mut harness);
    let stream = harness
        .server
        .state
        .privileged_connection_for_tests_as(crate::trust::Role::Shell);
    let placed = harness.run_with_remote(move |server| {
        let mut app = super::window_bar::client(own);
        let (mut w, row) = super::window_bar::filled(&mut app);
        w.color = 0;
        w.toplevel.set_title("clear".into());
        if let Some(tone) = tone {
            row.set_tone(0xFF00_0000 | tone.rgb);
        }
        row.set_content(content.into());
        if floating {
            // It has the buttons then.
            server.on_server(|h| h.chord(&[ALT, F]));
        }
        app.roundtrip();
        app.ack_and_commit(&w);
        app.roundtrip();
        let mut shell =
            TestClient::from_connection(Connection::from_socket(stream).expect("connection"));
        let panel = shell.map_layer(&LayerSpec::centered(
            Layer::Top,
            (233, 300),
            KeyboardInteractivity::None,
        ));
        shell.commit_layer_clear(&panel);
        shell.dispatch_until("listed", |e| e.shell.identifier("clear").is_some());
        let id = shell.events.shell.identifier("clear").unwrap();
        shell
            .shell()
            .set_menu_preview(&panel.surface, id, 10, 10, 213, 280);
        shell.dispatch_until("placed", |e| !e.shell.menu_placed.is_empty());
        let placed = shell.events.shell.menu_placed[0].clone();
        std::mem::forget((app, w, row, shell, panel));
        placed
    });
    for _ in 0..10 {
        harness.step();
    }
    let (_, x, y, w, _) = placed;
    let state = &harness.server.state;
    let size = state.windows.by_id(WindowId(1)).expect("the window");
    let k = f64::from(w) / f64::from(size.window.geometry().size.w);
    let mut gpu = renderer();
    let (fw, _, frame) = frame_at_scale(&mut gpu, state, 1.0);
    let at = |x: i32, y: i32| {
        let i = (y as usize * fw + x as usize) * 4;
        [frame[i], frame[i + 1], frame[i + 2]].map(i32::from)
    };
    let far = |a: [i32; 3], b: [i32; 3]| (0..3).map(|i| (a[i] - b[i]).abs()).max().unwrap();
    // On the output: the panel's origin plus the placed rectangle.
    let (left, top) = (283 + x, 150 + y);
    let tone = tone.unwrap_or(state.theme().bar(true));
    let tone = [tone.r(), tone.g(), tone.b()].map(i32::from);
    let mid = |v: f64| (v * k).round() as i32;
    let bar = at(left + w - 20, top + mid(17.0));
    assert!(far(bar, tone) <= 3, "the bar's tone: {bar:?}, not {tone:?}");
    let below = at(left + w - 20, top + mid(60.0));
    assert!(
        far(below, tone) > 3,
        "the app's own part is clear: {below:?}"
    );
    // A glyph in each button's place, none in a tile.
    for button in 0..3 {
        let mut most = 0;
        // Round the button's centre, inside the picture's rounded corner.
        let centre = f64::from(button * 34 + 17);
        for px in mid(centre - 6.0)..=mid(centre + 6.0) {
            for py in mid(11.0)..=mid(23.0) {
                most = most.max(far(at(left + px, top + py), tone));
            }
        }
        if floating {
            // Minimize is a half-pixel line here.
            assert!(most > 30, "button {button}: {most}");
        } else {
            assert!(most <= 3, "no button {button} in a tile: {most}");
        }
    }
}

/// Frames drawn into one target with one damage tracker, as on DRM (each frame draws
/// only what changed since the one before).
#[cfg(debug_assertions)]
struct Kept {
    target: GlesTexture,
    tracker: OutputDamageTracker,
}

#[cfg(debug_assertions)]
impl Kept {
    fn new(renderer: &mut GlesRenderer) -> Self {
        let target: GlesTexture = renderer
            .create_buffer(Fourcc::Abgr8888, Size::from((800, 600)))
            .expect("offscreen buffer");
        Self {
            target,
            tracker: OutputDamageTracker::new((800, 600), 1.0, Transform::Normal),
        }
    }

    fn frame(&mut self, renderer: &mut GlesRenderer, state: &crate::state::Sash) -> Vec<u8> {
        use smithay::backend::renderer::ExportMem;
        use smithay::utils::{Buffer, Rectangle};
        let mut elements = render::cursor_elements(state, renderer, 1.0);
        elements.extend(render::output_elements(state, renderer, 1.0));
        let mut framebuffer = renderer.bind(&mut self.target).expect("bind");
        self.tracker
            .render_output(
                renderer,
                &mut framebuffer,
                1,
                &elements,
                render::clear_color(state),
            )
            .expect("render");
        let mapping = renderer
            .copy_framebuffer(
                &framebuffer,
                Rectangle::from_size(Size::<i32, Buffer>::from((800, 600))),
                Fourcc::Abgr8888,
            )
            .expect("copy");
        drop(framebuffer);
        renderer.map_texture(&mapping).expect("map").to_vec()
    }
}

/// Owner, 2026-12-18: the switchers showed only their glass the first time. The shell
/// reports where the previews go when its panel is configured, before its first buffer;
/// sash-wm kept them only from a mapped surface, so they were lost until the next Tab.
/// Here the previews come before the panel's first buffer, with its glass, and every
/// frame from the first one it is in shows the windows in them.
/// Run: `cargo test -p sash-wm -- --ignored gpu_switcher_previews_before`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_switcher_previews_before_the_panels_first_buffer() {
    use super::client::layer::LayerSpec;
    use super::harness::keys::TAB;
    use wayland_protocols_wlr::layer_shell::v1::client::{
        zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
    };
    let mut renderer = renderer();
    let mut harness = Harness::new();
    harness.server.state.dim = false;
    let socket = harness.socket_path();
    let shell = harness
        .server
        .state
        .privileged_connection_for_tests_as(crate::trust::Role::Shell);
    let mut kept = Kept::new(&mut renderer);
    let held = harness.run_with_remote(move |server| {
        let mut windows = Vec::new();
        for color in COLORS {
            let mut c = TestClient::connect(&socket);
            let mut w = c.create_window_without_commit();
            w.color = color;
            w.surface.commit();
            c.dispatch_until("configure", |e| e.configures >= 1);
            c.ack_and_commit(&w);
            server.pointer_over_focused();
            windows.push((c, w));
        }
        for (c, _) in &mut windows {
            c.roundtrip();
        }
        windows
    });
    for _ in 0..5 {
        harness.step();
    }
    // The desktop before the switcher, as the screen had it.
    let _ = kept.frame(&mut renderer, &harness.server.state);
    let held = harness.run_with_remote(move |server| {
        let mut shell = TestClient::from_connection(
            wayland_client::Connection::from_socket(shell).expect("connection"),
        );
        server.on_server(|h| {
            h.pointer_to(790.0, 590.0);
            h.key(ALT, KeyState::Pressed);
            h.chord(&[TAB]);
            h.server.state.switcher_reveal_now();
        });
        shell.dispatch_until("shown", |e| !e.shell.switcher_shown.is_empty());
        let panel = shell.create_layer(&LayerSpec::centered(
            Layer::Overlay,
            (500, 200),
            KeyboardInteractivity::None,
        ));
        let id = wayland_client::Proxy::id(&panel.layer);
        shell.dispatch_until("configure", |e| {
            e.layers
                .surfaces
                .get(&id)
                .is_some_and(|i| !i.configures.is_empty())
        });
        let rects: Vec<u8> = [20, 20, 100, 100, 140, 20, 100, 100, 260, 20, 100, 100]
            .iter()
            .flat_map(|v: &i32| v.to_ne_bytes())
            .collect();
        // As the shell does once configured: the previews, the glass, then the buffer.
        shell.shell().set_switcher_previews(&panel.surface, rects);
        shell.roundtrip();
        let surface_id = wayland_client::Proxy::id(&panel.surface).protocol_id();
        server.on_server(move |h| {
            let s = h
                .server
                .state
                .layers
                .entries
                .iter()
                .map(|e| e.handle.wl_surface().clone())
                .find(|s| {
                    smithay::reexports::wayland_server::Resource::id(s).protocol_id() == surface_id
                })
                .expect("the panel");
            crate::blur::set_region(
                &s,
                Some(crate::blur::Region {
                    rect: smithay::utils::Rectangle::from_size((500, 200).into()),
                    radius: 34.0,
                }),
            );
        });
        shell.ack_and_commit_layer(&panel);
        (held, shell, panel)
    });
    for _ in 0..5 {
        harness.step();
    }
    let at = |pixels: &[u8], x: usize, y: usize| {
        let i = (y * 800 + x) * 4;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    let rgb = |c: u32| {
        let [b, g, r, _] = c.to_le_bytes();
        [r, g, b]
    };
    // The first frame with the panel, and the still ones after it.
    for n in 0..3 {
        let frame = kept.frame(&mut renderer, &harness.server.state);
        assert_eq!(
            at(&frame, 160, 380),
            [0x20, 0x40, 0x60],
            "frame {n}: the panel"
        );
        // Most recent first: window 3's colour in the first preview.
        assert_eq!(
            at(&frame, 220, 270),
            rgb(COLORS[2]),
            "frame {n}: the preview"
        );
    }
    std::mem::forget(held);
}

/// What the panel shows: the frame drawn as the backends draw it (a damage tracker made
/// from the output, as the DRM compositor reads it: the output's transform inverted),
/// into a buffer of the mode's size. RGBA rows of the panel as it is scanned out.
#[cfg(debug_assertions)]
fn panel_frame(renderer: &mut GlesRenderer, state: &crate::state::Sash) -> (usize, usize, Vec<u8>) {
    use smithay::backend::renderer::ExportMem;
    use smithay::utils::{Buffer, Rectangle};
    let output = state.output().expect("output");
    let mode = crate::output::mode_size(output);
    let buffer_size = Size::<i32, Buffer>::from((mode.w, mode.h));
    let mut target: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, buffer_size)
        .expect("offscreen buffer");
    let elements = render::output_elements(state, renderer, state.output_scale());
    let mapping = {
        let mut framebuffer = renderer.bind(&mut target).expect("bind");
        let mut damage = OutputDamageTracker::from_output(output);
        damage
            .render_output(
                renderer,
                &mut framebuffer,
                0,
                &elements,
                render::clear_color(state),
            )
            .expect("render");
        renderer
            .copy_framebuffer(
                &framebuffer,
                Rectangle::from_size(buffer_size),
                Fourcc::Abgr8888,
            )
            .expect("copy")
    };
    (
        mode.w as usize,
        mode.h as usize,
        renderer.map_texture(&mapping).expect("map").to_vec(),
    )
}

/// What the nested window shows: the frame drawn with the winit backend's tracker
/// (backend::winit::window_transform) into a buffer of the window's size, its rows
/// reversed (a GL window's framebuffer is bottom up). RGBA rows.
#[cfg(debug_assertions)]
fn window_frame(renderer: &mut GlesRenderer, state: &crate::state::Sash) -> Vec<u8> {
    use smithay::backend::renderer::ExportMem;
    use smithay::utils::{Buffer, Rectangle};
    let output = state.output().expect("output");
    let mode = crate::output::mode_size(output);
    let buffer_size = Size::<i32, Buffer>::from((mode.w, mode.h));
    let mut target: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, buffer_size)
        .expect("offscreen buffer");
    let elements = render::output_elements(state, renderer, state.output_scale());
    let mapping = {
        let mut framebuffer = renderer.bind(&mut target).expect("bind");
        let mut damage = OutputDamageTracker::new(
            mode,
            state.output_scale(),
            crate::backend::winit::window_transform(crate::output::transform_of(output)),
        );
        damage
            .render_output(
                renderer,
                &mut framebuffer,
                0,
                &elements,
                render::clear_color(state),
            )
            .expect("render");
        renderer
            .copy_framebuffer(
                &framebuffer,
                Rectangle::from_size(buffer_size),
                Fourcc::Abgr8888,
            )
            .expect("copy")
    };
    let pixels = renderer.map_texture(&mapping).expect("map").to_vec();
    let row = mode.w as usize * 4;
    pixels.chunks(row).rev().flatten().copied().collect()
}

/// The panel's pixel `(x, y)` as the upright picture's pixel (output::panel_to_upright
/// at the pixel's centre).
#[cfg(debug_assertions)]
fn upright_pixel(
    transform: Transform,
    (x, y): (usize, usize),
    (w, h): (usize, usize),
) -> (usize, usize) {
    let p = crate::output::panel_to_upright(
        transform,
        smithay::utils::Point::<f64, smithay::utils::Logical>::from((
            x as f64 + 0.5,
            y as f64 + 0.5,
        )),
        Size::from((w as f64, h as f64)),
    );
    (p.x.floor() as usize, p.y.floor() as usize)
}

/// Compares the panel's frame with the upright picture turned back pixel by pixel;
/// returns the worst difference.
#[cfg(debug_assertions)]
fn compare_turned(
    what: &str,
    transform: Transform,
    panel: &(usize, usize, Vec<u8>),
    upright: &[u8],
    upright_w: usize,
    tolerance: u8,
) -> u8 {
    let (w, h, pixels) = panel;
    let mut worst = 0;
    for y in 0..*h {
        for x in 0..*w {
            let (ux, uy) = upright_pixel(transform, (x, y), (*w, *h));
            let i = (y * w + x) * 4;
            let j = (uy * upright_w + ux) * 4;
            let diff = (0..4)
                .map(|k| pixels[i + k].abs_diff(upright[j + k]))
                .max()
                .unwrap_or(0);
            worst = worst.max(diff);
            assert!(
                diff <= tolerance,
                "{what}: panel pixel {x},{y} is {:?}, the upright picture's {ux},{uy} {:?}",
                &pixels[i..i + 4],
                &upright[j..j + 4]
            );
        }
    }
    worst
}

#[cfg(debug_assertions)]
fn save_rgba(name: &str, w: usize, h: usize, pixels: &[u8]) {
    if let Some(dir) = std::env::var_os(crate::capture::CAPTURE_DIR_VAR) {
        let png = crate::capture::encode_png(pixels, w as u32, h as u32).expect("png");
        let path = std::path::Path::new(&dir).join(name);
        std::fs::write(&path, png).expect("write");
        println!("wrote {}", path.display());
    }
}

/// Orientation (owner, 2026-12-19): at each of the four transforms the 800 x 600 panel
/// shows the upright picture turned, and only the frame is turned:
/// - the upright picture (the capture path, also what screenshots and screen capture
///   draw) is the layout's orientation (600 x 800 for 90 and 270) and matches the CPU
///   reference over both windows (rounded masks, outline, bar, dim; shm and dmabuf);
/// - the panel's frame, drawn as the backends draw it, is that picture turned, pixel by
///   pixel (the rounded-mask and shape shaders under the output's transform);
/// - a screenshot of the screen is the upright picture;
/// - an absolute pointer at a panel pixel showing window 2 lands on window 2 (input and
///   drawing agree on the direction);
/// - at 1.5 the turned frame still matches the upright picture.
///   With SASH_CAPTURE_DIR set, writes each panel frame and upright picture.
///   Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_orientation`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_orientation_turns_only_the_frame() {
    let device = EGLDevice::enumerate()
        .expect("EGL device enumeration")
        .find(|d| d.render_device_path().is_ok())
        .expect("a GPU render node");
    // Safety: the display outlives every context made on it in this test.
    let display = unsafe { EGLDisplay::new(device) }.expect("EGL display");
    let new_renderer = || {
        let context = EGLContext::new(&display).expect("EGL context");
        unsafe { GlesRenderer::new(context) }.expect("GLES renderer")
    };
    let mut client_gpu = new_renderer();
    let mut harness = rounded_scene(&mut client_gpu, false);
    let mut gpu = new_renderer();
    const TOLERANCE: u8 = 3;
    let contents = [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0]];
    for transform in crate::output::TRANSFORMS {
        let name = crate::display_mode::transform_text(transform);
        {
            let state = &mut harness.server.state;
            // Only the output turns: the windows keep their places (window 2 runs off
            // a portrait output's right edge; only what is shown is compared).
            state.set_output_transform(transform);
        }
        for _ in 0..4 {
            harness.step();
        }
        let state = &harness.server.state;
        let upright = crate::output::physical_size(state.output().unwrap());
        let (uw, uh) = (upright.w as usize, upright.h as usize);
        let want = if matches!(transform, Transform::_90 | Transform::_270) {
            (600, 800)
        } else {
            (800, 600)
        };
        assert_eq!((uw, uh), want, "{name}: the upright size");
        let picture = crate::capture::render_rgba(&mut gpu, state, upright).expect("capture");
        save_rgba(&format!("orientation-{name}-upright.png"), uw, uh, &picture);
        // The upright picture against the CPU reference, over both windows.
        let reference = reference_frame_on(state, &contents, 1.0, (want.0 as i32, want.1 as i32));
        for id in 1..=2u64 {
            let p = state
                .windows
                .layout
                .frame(crate::layout::WindowId(id), 1.0)
                .expect("frame")
                .physical;
            for y in (p.loc.y - 2..p.loc.y + p.size.h + 2).filter(|y| (0..uh as i32).contains(y)) {
                for x in
                    (p.loc.x - 2..p.loc.x + p.size.w + 2).filter(|x| (0..uw as i32).contains(x))
                {
                    let i = (y as usize * uw + x as usize) * 4;
                    let got = [picture[i], picture[i + 1], picture[i + 2]];
                    let want = reference.at(x, y);
                    let diff = (0..3).map(|k| want[k].abs_diff(got[k])).max().unwrap_or(0);
                    assert!(
                        diff <= TOLERANCE,
                        "{name}, window {id}: pixel {x},{y} is {got:?}, the reference {want:?}"
                    );
                }
            }
        }
        // The panel: the upright picture turned.
        let panel = panel_frame(&mut gpu, state);
        assert_eq!((panel.0, panel.1), (800, 600), "{name}: the panel's size");
        save_rgba(
            &format!("orientation-{name}-panel.png"),
            panel.0,
            panel.1,
            &panel.2,
        );
        let worst = compare_turned(name, transform, &panel, &picture, uw, TOLERANCE);
        println!("{name}: panel against the upright picture, worst difference {worst}");
        // The nested window's tracker (its turn composed with the GL window's vertical
        // flip): its rows read bottom up show the same panel.
        let window = window_frame(&mut gpu, state);
        assert!(
            window == panel.2,
            "{name}: the nested window shows the panel"
        );
        // A screenshot of the screen is the upright picture.
        let shot = crate::screenshot::take(
            &mut gpu,
            state,
            upright,
            render::Shot::Screen,
            crate::layout::Rect::new(0, 0, upright.w, upright.h),
        )
        .expect("screenshot");
        assert_eq!(
            (shot.width as usize, shot.height as usize),
            (uw, uh),
            "{name}: the screenshot is upright"
        );
        assert!(
            shot.pixels == picture,
            "{name}: the screenshot shows the picture"
        );
        // A panel pixel showing window 2's red client: the pointer there is over
        // window 2.
        let (pw, ph, pixels) = &panel;
        let red = (0..*ph)
            .flat_map(|y| (0..*pw).map(move |x| (x, y)))
            .find(|&(x, y)| {
                let i = (y * pw + x) * 4;
                pixels[i] > 200 && pixels[i + 1] < 40 && pixels[i + 2] < 40
            })
            .expect("window 2 on the panel");
        let fraction = (
            (red.0 as f64 + 0.5) / *pw as f64,
            (red.1 as f64 + 0.5) / *ph as f64,
        );
        let state = &mut harness.server.state;
        state.pointer_moved_on_panel(fraction.into(), 0);
        let at = state.seat.get_pointer().unwrap().current_location();
        assert_eq!(
            state.pointer_hit(at).0,
            Some(crate::layout::WindowId(2)),
            "{name}: panel pixel {red:?} shows window 2; the pointer went to {at:?}"
        );
    }
    // Frame to frame at 90 with one kept tracker (as the backends draw): a hovered
    // button's damage, turned, gives the same panel as a whole new frame.
    {
        use smithay::backend::renderer::ExportMem;
        use smithay::utils::{Buffer, Rectangle};
        harness.server.state.set_output_transform(Transform::_90);
        harness
            .server
            .state
            .pointer_moved_to((590.0, 790.0).into(), 0);
        for _ in 0..4 {
            harness.step();
        }
        let output = harness.server.state.output().cloned().expect("output");
        let mode = crate::output::mode_size(&output);
        let buffer_size = Size::<i32, Buffer>::from((mode.w, mode.h));
        let mut target: GlesTexture = gpu
            .create_buffer(Fourcc::Abgr8888, buffer_size)
            .expect("offscreen buffer");
        let mut tracker = OutputDamageTracker::from_output(&output);
        let mut kept_frame = |gpu: &mut GlesRenderer, state: &crate::state::Sash| {
            let elements = render::output_elements(state, gpu, 1.0);
            let mut framebuffer = gpu.bind(&mut target).expect("bind");
            let result = tracker
                .render_output(
                    gpu,
                    &mut framebuffer,
                    1,
                    &elements,
                    render::clear_color(state),
                )
                .expect("render");
            let damaged = result.damage.map_or(0, |d| d.len());
            let mapping = gpu
                .copy_framebuffer(
                    &framebuffer,
                    Rectangle::from_size(buffer_size),
                    Fourcc::Abgr8888,
                )
                .expect("copy");
            drop(framebuffer);
            (damaged, gpu.map_texture(&mapping).expect("map").to_vec())
        };
        let _ = kept_frame(&mut gpu, &harness.server.state);
        // Over window 1's close button (upright).
        harness
            .server
            .state
            .pointer_moved_to((57.0, 57.0).into(), 0);
        for _ in 0..2 {
            harness.step();
        }
        let (damaged, kept) = kept_frame(&mut gpu, &harness.server.state);
        let fresh = panel_frame(&mut gpu, &harness.server.state);
        println!("90, frame to frame: {damaged} damaged rectangles");
        assert!(damaged > 0, "the hover drew something");
        assert!(
            kept == fresh.2,
            "the kept tracker's frame is the whole new frame"
        );
    }
    // Scale and transform together: the turned frame is still the upright picture.
    for transform in [Transform::_90, Transform::_270] {
        let state = &mut harness.server.state;
        state.set_output_transform(transform);
        state.set_output_scale(1.5);
        state.arrange();
        for _ in 0..4 {
            harness.step();
        }
        let state = &harness.server.state;
        let upright = crate::output::physical_size(state.output().unwrap());
        let picture = crate::capture::render_rgba(&mut gpu, state, upright).expect("capture");
        let panel = panel_frame(&mut gpu, state);
        let name = format!("{} x1.5", crate::display_mode::transform_text(transform));
        let worst = compare_turned(
            &name,
            transform,
            &panel,
            &picture,
            upright.w as usize,
            TOLERANCE,
        );
        println!("{name}: worst difference {worst}");
    }
}

/// Orientation and the blur: the glass window's blur (its passes draw upright, on the
/// upright size) turns with the frame like everything else.
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_orientation_blur`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_orientation_blur_turns_with_the_frame() {
    let mut harness = blur_scene(crate::layout::Rect::new(100, 150, 400, 500), None);
    harness.server.state.set_output_transform(Transform::_90);
    harness.server.state.windows.layout.set_floating_rect(
        crate::layout::WindowId(4),
        crate::layout::Rect::new(100, 150, 400, 500),
    );
    harness.server.state.arrange();
    for _ in 0..4 {
        harness.step();
    }
    let state = &harness.server.state;
    let mut gpu = renderer();
    let upright = crate::output::physical_size(state.output().unwrap());
    assert_eq!((upright.w, upright.h), (600, 800));
    let picture = crate::capture::render_rgba(&mut gpu, state, upright).expect("capture");
    let passes = state.blur.borrow().passes;
    assert!(passes > 0, "the blur was drawn");
    save_rgba("orientation-blur-upright.png", 600, 800, &picture);
    let panel = panel_frame(&mut gpu, state);
    save_rgba("orientation-blur-panel.png", panel.0, panel.1, &panel.2);
    let worst = compare_turned("blur", Transform::_90, &panel, &picture, 600, 3);
    println!("blur at 90: worst difference {worst}, passes {passes}");
}

/// Renders the output at `scale` over the clear colour `clear`: RGBA rows.
#[cfg(debug_assertions)]
fn frame_over(
    renderer: &mut GlesRenderer,
    state: &crate::state::Sash,
    scale: f64,
    clear: [f32; 4],
) -> (usize, usize, Vec<u8>) {
    use smithay::backend::renderer::ExportMem;
    use smithay::utils::{Buffer, Physical, Rectangle};
    let (w, h) = (
        (800.0 * scale).round() as i32,
        (600.0 * scale).round() as i32,
    );
    let size: Size<i32, Physical> = (w, h).into();
    let buffer_size = Size::<i32, Buffer>::from((w, h));
    let mut target: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, buffer_size)
        .expect("offscreen buffer");
    let elements = render::output_elements(state, renderer, scale);
    let mapping = {
        let mut framebuffer = renderer.bind(&mut target).expect("bind");
        let mut damage = OutputDamageTracker::new(size, scale, Transform::Normal);
        damage
            .render_output(renderer, &mut framebuffer, 0, &elements, clear)
            .expect("render");
        renderer
            .copy_framebuffer(
                &framebuffer,
                Rectangle::from_size(buffer_size),
                Fourcc::Abgr8888,
            )
            .expect("copy")
    };
    (
        w as usize,
        h as usize,
        renderer.map_texture(&mapping).expect("map").to_vec(),
    )
}

/// A slow client during a resize (owner, 2026-12-20), on the real GPU path at scales 1
/// and 1.5: two rounded tiles with gaps, the left one (unfocused, dimmed) still at a
/// small old buffer. Over a magenta clear colour (standing in for whatever is behind
/// the window), every pixel of its client area inside the rounded shape is either its
/// buffer's colour or the backing (the page under the dim); none is magenta. Its
/// cut-off bottom-right corner still shows the clear colour (the backing stays inside
/// the mask). With SASH_CAPTURE_DIR set, writes the frames (solid-colour test windows).
/// Run: `cargo test -p sash-wm -- --ignored --nocapture gpu_backing`.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_backing_fills_what_a_slow_buffer_leaves() {
    const MAGENTA: [u8; 3] = [255, 0, 255];
    const CLIENT: [u8; 3] = [0x20, 0x90, 0x40];
    let mut harness = Harness::new();
    harness
        .server
        .state
        .windows
        .layout
        .set_gaps(crate::layout::gaps::Gaps::DEFAULT);
    harness
        .server
        .state
        .windows
        .layout
        .set_radius(crate::layout::shape::RADIUS);
    let socket = harness.socket_path();
    harness.run_with_remote(move |server| {
        let mut c1 = TestClient::connect(&socket);
        let mut w1 = c1.create_window_without_commit();
        w1.color = 0xff00_0000 | u32::from_be_bytes([0, CLIENT[0], CLIENT[1], CLIENT[2]]);
        std::mem::forget(c1.decorate(&w1, None));
        w1.surface.commit();
        c1.dispatch_until("configure", |e| e.configures >= 1);
        c1.ack_and_commit(&w1);
        let acked = c1.events.configures;
        server.pointer_over_focused();
        let mut c2 = TestClient::connect(&socket);
        let mut w2 = c2.create_window_without_commit();
        w2.color = 0xff_30_40_c0;
        std::mem::forget(c2.decorate(&w2, None));
        w2.surface.commit();
        c2.dispatch_until("configure", |e| e.configures >= 1);
        c2.ack_and_commit(&w2);
        // Window 1 was halved: it acks, but its buffer is still small (behind).
        c1.roundtrip();
        assert!(c1.events.configures > acked, "window 1 reconfigured");
        c1.ack_and_commit_size(&w1, (200, 150));
        std::mem::forget((c1, c2, w1, w2));
    });
    for _ in 0..20 {
        harness.step();
    }
    let state = &harness.server.state;
    assert_eq!(state.windows.focused(), Some(crate::layout::WindowId(2)));
    let theme = state.theme();
    let backing = sash_theme::over(theme.dim, theme.page);
    let backing = [backing.r(), backing.g(), backing.b()];
    let client = {
        let dimmed = sash_theme::over(
            theme.dim,
            sash_theme::Color::hex(u32::from_be_bytes([0, CLIENT[0], CLIENT[1], CLIENT[2]])),
        );
        [dimmed.r(), dimmed.g(), dimmed.b()]
    };
    let near = |a: [u8; 3], b: [u8; 3]| a.iter().zip(b).all(|(x, y)| x.abs_diff(y) <= 3);
    let mut gpu = renderer();
    for scale in [1.0, 1.5] {
        let (clip, strips) =
            render::uncovered_for_tests(state, crate::layout::WindowId(1), scale).expect("drawn");
        assert_eq!(strips.len(), 2, "right and bottom at {scale}");
        let shape = state
            .windows
            .layout
            .shape(crate::layout::WindowId(1), state.px(scale))
            .expect("rounded");
        let (w, h, pixels) = frame_over(&mut gpu, state, scale, [1.0, 0.0, 1.0, 1.0]);
        save_rgba(&format!("backing-x{scale}.png"), w, h, &pixels);
        let at = |x: i32, y: i32| {
            let i = (y as usize * w + x as usize) * 4;
            [pixels[i], pixels[i + 1], pixels[i + 2]]
        };
        let (mut backed, mut buffered) = (0, 0);
        for y in clip.loc.y..clip.loc.y + clip.size.h {
            for x in clip.loc.x..clip.loc.x + clip.size.w {
                // Inside the rounded shape, clear of the outline's ring and the border band
                // along it (pixels there blend with the edge, the ring and the band).
                if shape.distance(x as f32 + 0.5, y as f32 + 0.5) > -(1.0 + scale as f32) {
                    continue;
                }
                let p = at(x, y);
                assert!(
                    !near(p, MAGENTA),
                    "({x}, {y}) shows what is behind at {scale}"
                );
                let strip = strips
                    .iter()
                    .any(|s| s.contains(smithay::utils::Point::from((x, y))));
                if strip {
                    assert!(
                        near(p, backing),
                        "({x}, {y}) {p:?} not the backing at {scale}"
                    );
                    backed += 1;
                } else {
                    assert!(
                        near(p, client),
                        "({x}, {y}) {p:?} not the buffer at {scale}"
                    );
                    buffered += 1;
                }
            }
        }
        // The cut-off corner: the clear colour, outside the mask.
        let frame = state
            .windows
            .layout
            .frame(crate::layout::WindowId(1), state.px(scale))
            .expect("frame")
            .physical;
        let corner = at(
            frame.loc.x + frame.size.w - 1,
            frame.loc.y + frame.size.h - 1,
        );
        assert!(
            near(corner, MAGENTA),
            "{corner:?}: the corner is cut at {scale}"
        );
        println!("scale {scale}: {backed} backing pixels, {buffered} buffer pixels, none behind");
    }
}

/// The backing's cost (owner, 2026-12-20): full-frame render time of ten tiles with
/// gaps and bars at 3440x1440, every client at its tile's size (no backing drawn), then
/// every client behind at 100 x 100 (two backing strips each), the dim on.
/// Run: `cargo test -p sash-wm --release -- --ignored --nocapture gpu_backing_cost`.
#[test]
#[ignore = "needs a GPU"]
fn gpu_backing_cost() {
    let mut renderer = renderer();
    let (w, h) = (3440, 1440);
    let size: Size<i32, smithay::utils::Physical> = (w, h).into();
    let mut target: GlesTexture = renderer
        .create_buffer(Fourcc::Abgr8888, (w, h).into())
        .expect("offscreen buffer");
    for behind in [false, true, false, true] {
        let mut harness = Harness::new();
        harness
            .server
            .state
            .windows
            .layout
            .set_gaps(crate::layout::gaps::Gaps::DEFAULT);
        ten_tiled_behind(&mut harness, (w, h), behind);
        harness
            .server
            .state
            .windows
            .layout
            .set_radius(crate::layout::shape::RADIUS);
        let strips: usize = (1..=10)
            .filter_map(|i| {
                render::uncovered_for_tests(&harness.server.state, crate::layout::WindowId(i), 1.0)
            })
            .map(|(_, s)| s.len())
            .sum();
        let mut times = Vec::new();
        for _ in 0..300 {
            let start = Instant::now();
            let elements = render::output_elements(&harness.server.state, &mut renderer, 1.0);
            let mut framebuffer = renderer.bind(&mut target).expect("bind");
            let mut damage = OutputDamageTracker::new(size, 1.0, Transform::Normal);
            let result = damage
                .render_output(
                    &mut renderer,
                    &mut framebuffer,
                    0,
                    &elements,
                    render::clear_color(&harness.server.state),
                )
                .expect("render");
            result.sync.wait().expect("GPU done");
            times.push(start.elapsed());
        }
        let scene = if behind {
            "clients behind"
        } else {
            "clients at size"
        };
        percentiles(
            &format!("{w}x{h}, full frame, 10 tiles, {scene}, {strips} backing strips"),
            times,
        );
    }
}
