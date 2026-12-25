// SPDX-License-Identifier: Apache-2.0

//! What sash-wm draws outside the edge of the shell's glass (owner, 2026-12-24;
//! glass_shadow.rs): who may ask, that it needs glass, and, with a GPU, that it is drawn
//! as worked out, only outside the panel, once, and at no cost while nothing changes.

#[cfg(debug_assertions)]
use smithay::backend::renderer::{
    element::{Element, Id},
    gles::GlesRenderer,
    utils::CommitCounter,
};
use smithay::{reexports::wayland_server::protocol::wl_surface::WlSurface, utils::Scale};
use wayland_client::Connection;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1::Layer, zwlr_layer_surface_v1::KeyboardInteractivity,
};

use super::{
    client::{TestClient, layer::LayerSpec},
    gpu::{renderer, ten_floating_on},
    harness::Harness,
};
use crate::{
    glass_shadow::{asked, shape_of},
    render,
    state::Sash,
    trust::Role,
};

/// The shell with a panel of 400 x 200 in the middle of the 800 x 600 output (at 200, 200)
/// that is glass, its outer edge asked for when `shadow`. The light theme.
fn panel(shadow: bool) -> Harness {
    let mut harness = Harness::new();
    let state = &mut harness.server.state;
    state.appearance = sash_theme::Appearance::Light;
    let stream = state.privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |_| {
        let mut shell = TestClient::from_connection(Connection::from_socket(stream).unwrap());
        let spec = LayerSpec::centered(Layer::Top, (400, 200), KeyboardInteractivity::None);
        let layer = shell.map_layer(&spec);
        // See-through, so what is under it shows.
        shell.commit_layer_clear(&layer);
        shell.glass_panel(&layer.surface, (400, 200), shadow);
        // The panel stays for the rest of the test.
        std::mem::forget((shell, layer));
    });
    harness.step();
    harness
}

fn surface(state: &Sash) -> WlSurface {
    state.layers.entries[0].handle.wl_surface().clone()
}

fn at_rest(state: &Sash, scale: f64) -> Option<crate::layout::shape::Shape> {
    shape_of(
        state,
        &surface(state),
        (200.0, 200.0).into(),
        Scale::from(scale),
    )
}

/// Only the shell may ask: Settings and Files, which may ask for blur, are ignored (and
/// stay connected), and their windows get none.
#[test]
fn only_the_shell_gets_a_glass_shadow() {
    let harness = panel(true);
    assert!(asked(&surface(&harness.server.state)));
    for role in [Role::Settings, Role::Files] {
        let mut harness = Harness::new();
        let stream = harness
            .server
            .state
            .privileged_connection_for_tests_as(role);
        harness.run_with_remote(move |server| {
            let mut app = TestClient::from_connection(Connection::from_socket(stream).unwrap());
            let window = app.create_window();
            app.glass_panel(&window.surface, (400, 200), true);
            app.roundtrip();
            server.on_server(move |h| {
                let id = crate::layout::WindowId(1);
                let surface = h.server.state.windows.by_id(id).expect("a window");
                let surface = surface.window.toplevel().unwrap().wl_surface().clone();
                assert!(crate::blur::region_of(&surface).is_some(), "{role:?}: blur");
                assert!(!asked(&surface), "{role:?}: no shadow");
            });
            app.roundtrip();
        });
    }
}

/// It follows the glass: none before the shell asks, none with the glass effect off, none
/// once the region is gone. It never changes where the panel is, what it reserves or what
/// is under the pointer beside it.
#[test]
fn it_needs_glass_and_changes_nothing_else() {
    assert_eq!(at_rest(&panel(false).server.state, 1.0), None);
    let mut harness = panel(true);
    let state = &mut harness.server.state;
    let shape = at_rest(state, 1.0).expect("glass");
    assert_eq!(
        (shape.x, shape.y, shape.w, shape.h),
        (200.0, 200.0, 400.0, 200.0)
    );
    assert_eq!(shape.radii, [26.0; 4]);
    let entry = &state.layers.entries[0];
    assert_eq!(entry.rect, crate::layout::Rect::new(200, 200, 400, 200));
    assert_eq!(state.windows.layout.area(), state.windows.layout.output());
    state.settings.values.glass = false;
    assert_eq!(at_rest(state, 1.0), None);
    state.settings.values.glass = true;
    assert!(at_rest(state, 1.0).is_some());
    crate::blur::set_region(&surface(state), None);
    assert_eq!(at_rest(state, 1.0), None);
}

/// The outer edge's element in a frame of `state`, if there is one: exactly one, right
/// above the panel's blur.
#[cfg(debug_assertions)]
fn drawn(gpu: &mut GlesRenderer, state: &Sash) -> Option<(Id, CommitCounter)> {
    let elements = render::output_elements(state, gpu, 1.0);
    let at: Vec<usize> = elements
        .iter()
        .enumerate()
        .filter(|(_, e)| matches!(e, render::OutputElement::Shader(_)))
        .map(|(i, _)| i)
        .collect();
    assert!(at.len() <= 1, "drawn once");
    let i = *at.first()?;
    assert!(
        matches!(elements[i + 1], render::OutputElement::Blur(_)),
        "above the blur, which does not see it"
    );
    Some((elements[i].id().clone(), elements[i].current_commit()))
}

/// The real shader at scales 1 and 1.5: every pixel outside the panel is the page
/// darkened as `Look::alpha` works it out (its own tests check that by hand), and every
/// pixel inside is what it is without a shadow. A few pixels are checked against numbers
/// worked out here. Still, it is the same element with nothing to redraw.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_glass_shadow_is_drawn_as_worked_out() {
    use super::gpu::{frame_at_scale, save_frame};
    use crate::glass_shadow::Look;
    let mut gpu = renderer();
    let (with, without) = (panel(true), panel(false));
    for scale in [1.0, 1.5] {
        let state = &with.server.state;
        let (w, h, frame) = frame_at_scale(&mut gpu, state, scale);
        save_frame(&format!("glass-shadow-{scale}.png"), scale, &frame);
        let (_, _, plain) = frame_at_scale(&mut gpu, &without.server.state, scale);
        let shape = at_rest(state, scale).expect("glass");
        let look = Look::new(shape, &state.theme().glass_edge(), scale as f32);
        let mut worst = 0.0f32;
        for y in 0..h {
            for x in 0..w {
                let i = (y * w + x) * 4;
                let black = look.alpha(x as f32 + 0.5, y as f32 + 0.5);
                for c in 0..3 {
                    let want = f32::from(plain[i + c]) * (1.0 - black);
                    let off = (f32::from(frame[i + c]) - want).abs();
                    worst = worst.max(off);
                    assert!(off <= 2.0, "({x}, {y}) at {scale}: {off}, black {black}");
                }
            }
        }
        println!("scale {scale}: worst difference {worst:.2} of 255");
    }
    // By hand (glass_shadow.rs has the sums): 16.0% black just above the top edge's
    // middle, 37.4% just below the bottom edge's, on the light page.
    assert_eq!(
        with.server.state.theme().page,
        sash_theme::Color::hex(0xFFFFFF)
    );
    let page = with.server.state.theme().page.rgba_f32()[0] * 255.0;
    let (w, _, frame) = frame_at_scale(&mut gpu, &with.server.state, 1.0);
    let red = |x: usize, y: usize| f32::from(frame[(y * w + x) * 4]);
    assert!(
        (red(400, 199) - page * 0.840).abs() <= 1.5,
        "{}",
        red(400, 199)
    );
    assert!(
        (red(400, 400) - page * 0.626).abs() <= 1.5,
        "{}",
        red(400, 400)
    );

    let state = &with.server.state;
    let first = drawn(&mut gpu, state).expect("drawn");
    assert_eq!(drawn(&mut gpu, state), Some(first), "still: no damage");
    assert_eq!(drawn(&mut gpu, &without.server.state), None);
}

/// What it costs on a big display: a dock, a panel and a menu, all glass, over ten windows,
/// with and without what is outside their edges, in turn. Every frame is drawn whole and
/// waited for on the GPU.
/// Run: `cargo test --release -p sash-wm -- --ignored --nocapture gpu_glass_shadow_cost`.
#[test]
#[ignore = "needs a GPU"]
fn gpu_glass_shadow_cost() {
    use smithay::{
        backend::{
            allocator::Fourcc,
            renderer::{Bind, Offscreen, damage::OutputDamageTracker, gles::GlesTexture},
        },
        utils::{Physical, Size, Transform},
    };
    use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::Anchor;
    let mut gpu = renderer();
    for (w, h) in [(3440, 1440), (5120, 1440)] {
        let size: Size<i32, Physical> = (w, h).into();
        let mut target: GlesTexture = gpu
            .create_buffer(Fourcc::Abgr8888, (w, h).into())
            .expect("offscreen buffer");
        let mut harness = Harness::new();
        ten_floating_on(&mut harness, true, (w, h));
        let state = &mut harness.server.state;
        let stream = state.privileged_connection_for_tests_as(Role::Shell);
        harness.run_with_remote(move |_| {
            let mut shell = TestClient::from_connection(Connection::from_socket(stream).unwrap());
            // The dock, quick settings over it, a menu (top, right, bottom, left margins).
            for (size, anchor, margin) in [
                ((1200, 81), Anchor::Bottom, (0, 0, 13, 0)),
                ((377, 528), Anchor::Bottom | Anchor::Right, (0, 610, 107, 0)),
                ((233, 377), Anchor::Bottom | Anchor::Left, (0, 0, 107, 900)),
            ] {
                let mut spec = LayerSpec::centered(Layer::Top, size, KeyboardInteractivity::None);
                (spec.anchor, spec.margin) = (anchor, margin);
                let layer = shell.map_layer(&spec);
                shell.commit_layer_clear(&layer);
                shell.glass_panel(&layer.surface, (size.0 as i32, size.1 as i32), true);
                std::mem::forget(layer);
            }
            std::mem::forget(shell);
        });
        harness.step();
        let state = &harness.server.state;
        let panels: Vec<WlSurface> = state
            .layers
            .entries
            .iter()
            .map(|e| e.handle.wl_surface().clone())
            .collect();
        assert_eq!(panels.len(), 3);
        for shadow in [false, true, false, true] {
            for surface in &panels {
                crate::glass_shadow::set(surface, shadow);
            }
            let mut times = Vec::new();
            for i in 0..330 {
                let start = std::time::Instant::now();
                let elements = render::output_elements(state, &mut gpu, 1.0);
                let mut framebuffer = gpu.bind(&mut target).expect("bind");
                let mut damage = OutputDamageTracker::new(size, 1.0, Transform::Normal);
                let clear = render::clear_color(state);
                let result = damage
                    .render_output(&mut gpu, &mut framebuffer, 0, &elements, clear)
                    .expect("render");
                result.sync.wait().expect("GPU done");
                // The first ones make the blur and the shader.
                if i >= 30 {
                    times.push(start.elapsed());
                }
            }
            let name = if shadow { "after" } else { "before" };
            super::gpu::percentiles(&format!("{w}x{h}, dock, panel and menu, {name}"), times);
        }
    }
}
