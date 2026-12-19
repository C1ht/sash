// SPDX-License-Identifier: Apache-2.0

//! Nested backend: sash-wm runs as a window inside another Wayland or X11 session.
//!
//! Frames are drawn only when the host asks for one (winit's redraw event). winit
//! holds redraws back until the host's frame callback for the previous frame
//! arrives, so a hidden window draws nothing and clients get no frame callbacks.

use std::{
    cell::RefCell,
    rc::{Rc, Weak},
    time::{Duration, Instant},
};

use smithay::{
    backend::{
        SwapBuffersError,
        egl::{
            EGLContext,
            context::{GlAttributes, PixelFormatRequirements},
            ffi::egl,
        },
        renderer::{ImportDma, damage::OutputDamageTracker, gles::GlesRenderer},
        winit::{self, WinitEvent, WinitGraphicsBackend},
    },
    input::pointer::CursorImageStatus,
    output::{Output, OutputModeSource},
    reexports::{
        calloop::{
            EventLoop, LoopHandle,
            ping::PingSource,
            timer::{TimeoutAction, Timer},
        },
        winit::{dpi::LogicalSize, platform::wayland::WindowAttributesExtWayland, window::Window},
    },
    utils::{Physical, Size, Transform},
};

use super::recovery::{self, Failure, Recovery};
#[cfg(debug_assertions)]
use super::recovery::{Faults, Injected};
use crate::{dmabuf, keybinds::Modifier, output, render, server::Server, state::Sash};

/// Keybind modifier when nested: the host compositor usually captures Super.
pub const MODIFIER: Modifier = Modifier::Alt;

/// Recovery failed: nested sash-wm exits with `reason` as its error (the host is
/// unaffected).
fn give_up(state: &mut Sash, reason: &str) {
    tracing::error!(reason, "the renderer could not be recovered; exiting");
    record!(state, "renderer_gave_up");
    state.fatal = Some(format!("the renderer could not be recovered: {reason}"));
    state.loop_signal.stop();
}

/// Counts used to check that every resize leads to a rendered frame.
#[derive(Debug, Default)]
struct Counters {
    resizes_received: u64,
    redraws_received: u64,
    frames_rendered: u64,
}

struct Nested {
    backend: WinitGraphicsBackend<GlesRenderer>,
    output: Output,
    /// Debug builds: the outputs SASH_DEBUG_OUTPUTS adds (multi-monitor M1), each a
    /// slice of the window to the right of the first; empty otherwise.
    split: Vec<Output>,
    damage: OutputDamageTracker,
    counters: Counters,
    /// The cursor last applied to the host window: its generation, and whether it
    /// was a live cursor surface (a dying one falls back to the arrow).
    cursor_applied: Option<(u64, bool)>,
    /// Number of offscreen captures written (debug builds).
    #[cfg(debug_assertions)]
    captures: u32,
    /// Renderer recovery (CLAUDE.md): the failure episode and its retry timer. There is
    /// no flip watchdog nested: a hidden host window and a stall look the same.
    recovery: Recovery,
    retry_armed: bool,
    this: Weak<RefCell<Nested>>,
    loop_handle: LoopHandle<'static, Server>,
    /// Debug builds: injected renderer faults (SASH_DEBUG_FAIL_SWAPS and friends).
    #[cfg(debug_assertions)]
    render_faults: Faults,
}

/// A fault injected into a frame (debug builds), as an error of the frame.
#[derive(Debug)]
struct InjectedFault(Failure);

impl std::fmt::Display for InjectedFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "injected renderer fault: {:?}", self.0)
    }
}

impl std::error::Error for InjectedFault {}

/// Why a nested frame failed: Smithay's own "context lost", an EGL context-lost error
/// anywhere in the chain, or an injected fault; anything else is a failed frame.
fn classify(err: &(dyn std::error::Error + 'static)) -> Failure {
    if let Some(InjectedFault(failure)) = err.downcast_ref::<InjectedFault>() {
        return *failure;
    }
    if matches!(
        err.downcast_ref::<SwapBuffersError>(),
        Some(SwapBuffersError::ContextLost(_))
    ) || recovery::context_lost(err)
    {
        Failure::ContextLost
    } else {
        Failure::Frame
    }
}

/// The GL framebuffer of the winit window is upside down relative to the output, and
/// the output may be turned (Orientation): the tracker draws with the output's
/// inverse transform followed by a vertical flip.
fn damage_tracker(size: Size<i32, Physical>, scale: f64, output: Transform) -> OutputDamageTracker {
    OutputDamageTracker::new(size, scale, window_transform(output))
}

/// The transform a tracker is given for the window: the tracker draws with its
/// inverse, which must be the output's inverse transform then a vertical flip (as
/// matrices: flip times turn; Smithay's GLES renderer applies a transform as its
/// matrix).
pub(crate) fn window_transform(output: Transform) -> Transform {
    let wanted = Transform::Flipped180.matrix() * output.invert().matrix();
    let draw = ALL_TRANSFORMS
        .into_iter()
        .find(|t| t.matrix() == wanted)
        .unwrap_or(Transform::Flipped180);
    draw.invert()
}

const ALL_TRANSFORMS: [Transform; 8] = [
    Transform::Normal,
    Transform::_90,
    Transform::_180,
    Transform::_270,
    Transform::Flipped,
    Transform::Flipped90,
    Transform::Flipped180,
    Transform::Flipped270,
];

/// Sets the EGL swap interval of the window surface to 0.
///
/// Smithay leaves it at EGL's default of 1, which makes every buffer swap wait for
/// the host's frame callback inside EGL, on top of winit's own frame callback
/// throttling. Measured on Hyprland: 30 fps instead of 60, with the event loop blocked
/// ~17 ms per frame. Frame pacing comes from winit's redraw events alone.
fn disable_swap_wait(
    backend: &mut WinitGraphicsBackend<GlesRenderer>,
) -> Result<(), Box<dyn std::error::Error>> {
    let context = backend.renderer().egl_context();
    let display = context.display().get_display_handle();
    let context = context.get_context_handle();
    let surface = backend.egl_surface().get_surface_handle();
    // Safety: all handles come from the live backend, and the swap interval applies to
    // the surface current on this thread, which MakeCurrent sets just before.
    let ok = unsafe {
        egl::MakeCurrent(display.handle, surface, surface, context) == egl::TRUE
            && egl::SwapInterval(display.handle, 0) == egl::TRUE
    };
    if !ok {
        // Safety: plain error query on this thread.
        let error = unsafe { egl::GetError() };
        return Err(
            format!("setting the EGL swap interval to 0 failed: EGL error {error:#x}").into(),
        );
    }
    Ok(())
}

pub fn start(
    event_loop: &EventLoop<'static, Server>,
    state: &mut Sash,
    redraw_requests: PingSource,
) -> Result<(), Box<dyn std::error::Error>> {
    // `with_name` sets the Wayland app id and, on X11, WM_CLASS.
    let attributes = Window::default_attributes()
        .with_inner_size(LogicalSize::new(1280.0, 800.0))
        .with_title("Sash")
        .with_name("sash-wm", "sash-wm");
    let (mut backend, host_events) = winit::init_from_attributes::<GlesRenderer>(attributes)?;
    disable_swap_wait(&mut backend)?;

    let size = backend.window_size();
    let count = split_count();
    let output = output::create(state, "nested", slice_size(size, count));
    // Its scale (debug builds: SASH_DEBUG_SCALE) and the layout on its logical size;
    // the kept scale is applied with the settings, before any client connects.
    state.set_output_scale(output::chosen_scale(1.0));
    state.set_window_size(size.w, size.h);
    let split: Vec<Output> = (1..count)
        .map(|i| {
            let o = output::create(state, &format!("nested-{}", i + 1), slice_size(size, count));
            state.set_monitor_scale(i, state.output_scale());
            o
        })
        .collect();
    let nested = Rc::new_cyclic(|this| {
        RefCell::new(Nested {
            output,
            split,
            damage: damage_tracker(size, state.output_scale(), state.output_transform()),
            backend,
            counters: Counters::default(),
            cursor_applied: None,
            #[cfg(debug_assertions)]
            captures: 0,
            recovery: Recovery::default(),
            retry_armed: false,
            this: this.clone(),
            loop_handle: event_loop.handle(),
            #[cfg(debug_assertions)]
            render_faults: Faults::from_env(|name| std::env::var(name).ok()),
        })
    });

    let offer = dmabuf::offer(nested.borrow_mut().backend.renderer());
    if let Some((main_device, formats)) = offer {
        let for_imports = nested.clone();
        state.enable_dmabuf(
            main_device,
            formats,
            Box::new(move |buffer| {
                let mut nested = for_imports.borrow_mut();
                nested
                    .backend
                    .renderer()
                    .import_dmabuf(buffer, None)
                    .is_ok()
            }),
        );
    }

    let handle = event_loop.handle();
    let for_redraws = nested.clone();
    handle
        .insert_source(redraw_requests, move |_, _, _| {
            for_redraws.borrow().backend.window().request_redraw();
        })
        .map_err(|err| err.error)?;
    #[cfg(debug_assertions)]
    {
        use calloop::signals::{Signal, Signals};
        let for_capture = nested.clone();
        handle
            .insert_source(Signals::new(&[Signal::SIGUSR1])?, move |_, _, server| {
                for_capture.borrow_mut().capture(&server.state);
            })
            .map_err(|err| err.error)?;
    }
    handle
        .insert_source(host_events, move |event, _, server| {
            nested.borrow_mut().handle(event, &mut server.state);
        })
        .map_err(|err| err.error)?;

    Ok(())
}

impl Nested {
    /// Writes the current output to $SASH_CAPTURE_DIR/sash-wm-capture-<n>.png.
    #[cfg(debug_assertions)]
    fn capture(&mut self, state: &Sash) {
        use crate::capture::{CAPTURE_DIR_VAR, write_png};
        let Some(dir) = std::env::var_os(CAPTURE_DIR_VAR) else {
            tracing::warn!("SIGUSR1: set {CAPTURE_DIR_VAR} to capture the output");
            return;
        };
        self.captures += 1;
        let path =
            std::path::Path::new(&dir).join(format!("sash-wm-capture-{}.png", self.captures));
        // Upright (Orientation).
        let size = output::physical_size(&self.output);
        let start = std::time::Instant::now();
        match write_png(self.backend.renderer(), state, size, &path) {
            Ok(()) => tracing::info!(
                path = %path.display(),
                w = size.w,
                h = size.h,
                ms = start.elapsed().as_millis() as u64,
                "captured output"
            ),
            Err(err) => tracing::error!(%err, "capture failed"),
        }
    }

    fn handle(&mut self, event: WinitEvent, state: &mut Sash) {
        tracing::trace!(?event, "winit event");
        match event {
            WinitEvent::Resized { size, .. } => {
                self.counters.resizes_received += 1;
                tracing::debug!(w = size.w, h = size.h, counters = ?self.counters, "resize");
                let count = 1 + self.split.len();
                output::set_size(&self.output, slice_size(size, count));
                state.set_monitor_area(0, output::logical_size(&self.output));
                for (i, o) in self.split.iter().enumerate() {
                    output::set_size(o, slice_size(size, count));
                    state.set_monitor_area(i + 1, output::logical_size(o));
                }
                state.set_window_size(size.w, size.h);
                self.damage = damage_tracker(size, state.output_scale(), state.output_transform());
                self.backend.window().request_redraw();
            }
            WinitEvent::Redraw => {
                self.counters.redraws_received += 1;
                self.redraw(state);
            }
            WinitEvent::Input(event) => state.handle_input(event),
            WinitEvent::CloseRequested => state.loop_signal.stop(),
            WinitEvent::Focus(_) => {}
        }
    }

    /// Draws and submits a frame (a host redraw event, or a recovery retry).
    fn redraw(&mut self, state: &mut Sash) {
        // After a failed frame the retry timer draws the next one (M11a: the backoff
        // holds whatever asks for frames meanwhile).
        if self.retry_armed {
            return;
        }
        state.flush_pending_arrange();
        let input_since = state.windows.input_pending_since.take();
        state.frame_started();
        record!(state, "frame_start");
        let times = match self.render(state) {
            Ok(times) => times,
            Err(err) => {
                tracing::error!(%err, counters = ?self.counters, "rendering failed");
                let failure = classify(err.as_ref());
                self.renderer_failed(failure, state);
                return;
            }
        };
        if self.recovery.active() {
            tracing::info!("renderer recovered");
            record!(state, "renderer_recovered");
        }
        self.recovery.succeeded();
        self.counters.frames_rendered += 1;
        // From sash-wm handling the input (a drag motion, a keybind) to the frame
        // showing its effect being submitted, including the wait for the host.
        let input_to_frame_us = input_since.map(|t| t.elapsed().as_micros() as u64);
        tracing::debug!(
            frame_time_us = times.total_us(),
            render_us = times.render_us,
            submit_us = times.submit_us,
            input_to_frame_us,
            counters = ?self.counters,
            "frame"
        );
        if self.counters.frames_rendered == 1 {
            tracing::info!(
                startup_ms = state.started.elapsed().as_secs_f64() * 1000.0,
                "first frame submitted"
            );
        }
        #[cfg(feature = "debug-record")]
        self.record_frame(state, &times);
        // The frame drawn is on its way to the host: if it was the locked scene, the
        // lock is confirmed (a hidden host window draws nothing, so it waits).
        if self.split.is_empty() {
            let locked = state.take_lock_drawn();
            state.lock_frame_presented(locked);
            state.frame_presented(&self.output);
            // Screenshots asked for since the last frame (screenshot.rs), between frames.
            let size = output::physical_size(&self.output);
            crate::screenshot::serve(state, self.backend.renderer(), size);
            return;
        }
        // The split (debug builds): every slice was drawn in this frame.
        let outputs: Vec<Output> = std::iter::once(self.output.clone())
            .chain(self.split.iter().cloned())
            .collect();
        for (m, o) in outputs.iter().enumerate() {
            let locked = state.take_lock_drawn_on(m);
            state.lock_frame_presented_on(m, locked);
            state.frame_presented(o);
        }
        let size = output::physical_size(&self.output);
        crate::screenshot::serve(state, self.backend.renderer(), size);
        for (m, o) in outputs.iter().enumerate().skip(1) {
            let size = output::physical_size(o);
            crate::screenshot::serve_on(state, self.backend.renderer(), size, m);
        }
    }

    /// A frame failed: retry on a timer, rebuild the renderer, or give up.
    fn renderer_failed(&mut self, failure: Failure, state: &mut Sash) {
        let next = self.recovery.failed(failure, state.started.elapsed());
        tracing::warn!(?failure, ?next, "renderer failure");
        record!(
            state,
            "renderer_failure",
            "failure" => format!("{failure:?}"),
            "next" => format!("{next:?}"),
        );
        match next {
            recovery::Next::RetryIn(delay) => self.arm_retry(delay),
            recovery::Next::RebuildThenRetryIn(delay) => match self.rebuild_renderer() {
                Ok(()) => {
                    tracing::warn!("renderer rebuilt");
                    record!(state, "renderer_rebuilt");
                    self.arm_retry(delay);
                }
                Err(err) => give_up(state, &format!("rebuilding the renderer failed: {err}")),
            },
            recovery::Next::GiveUp(reason) => give_up(state, reason),
        }
    }

    /// A new EGL context and renderer for the same window (the same configuration as
    /// Smithay's winit backend uses, so the window's surface fits it), the swap interval
    /// set to 0 again, and a full redraw. Window buffers and cursor surfaces are imported
    /// into the new renderer as they are drawn: no client has to commit.
    fn rebuild_renderer(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let display = self.backend.renderer().egl_context().display().clone();
        let attributes = GlAttributes {
            version: (3, 0),
            profile: None,
            debug: cfg!(debug_assertions),
            vsync: false,
        };
        let context =
            EGLContext::new_with_config(&display, attributes, PixelFormatRequirements::_10_bit())
                .or_else(|_| {
                EGLContext::new_with_config(&display, attributes, PixelFormatRequirements::_8_bit())
            })?;
        *self.backend.renderer() = unsafe { GlesRenderer::new(context) }?;
        disable_swap_wait(&mut self.backend)?;
        self.damage = damage_tracker(
            self.backend.window_size(),
            output::scale_of(&self.output),
            output::transform_of(&self.output),
        );
        Ok(())
    }

    /// The failed frame is tried again after `delay`, from a timer: a host redraw event
    /// would wait for a frame callback that never comes (the frame was not committed).
    fn arm_retry(&mut self, delay: Duration) {
        if self.retry_armed {
            return;
        }
        let this = self.this.clone();
        let inserted =
            self.loop_handle
                .insert_source(Timer::from_duration(delay), move |_, _, server| {
                    if let Some(nested) = this.upgrade() {
                        let mut nested = nested.borrow_mut();
                        nested.retry_armed = false;
                        tracing::info!("renderer retry");
                        record!(server.state, "renderer_retry");
                        let size = nested.backend.window_size();
                        nested.damage = damage_tracker(
                            size,
                            output::scale_of(&nested.output),
                            output::transform_of(&nested.output),
                        );
                        nested.redraw(&mut server.state);
                    }
                    TimeoutAction::Drop
                });
        self.retry_armed = inserted.is_ok();
    }

    /// Debug recording: the frame's end and a screenshot if one is due. Nested, a named
    /// cursor is the host's (sash-wm draws only cursor surfaces).
    #[cfg(feature = "debug-record")]
    fn record_frame(&mut self, state: &mut Sash, times: &FrameTimes) {
        if state.recorder.is_none() {
            return;
        }
        let surface = state.cursor_surface().is_some();
        let pointer = state.seat.get_pointer().map(|p| p.current_location());
        if let Some(recorder) = state.recorder.as_mut() {
            crate::record::Counters::bump(&recorder.counters.frames_rendered);
            if surface && let Some(p) = pointer {
                recorder.cursor_drawn((p.x.round() as i32, p.y.round() as i32));
            }
            recorder.push(
                "frame_end",
                vec![
                    ("queued", true.into()),
                    ("render_us", times.render_us.into()),
                    ("submit_us", times.submit_us.into()),
                    ("cursor", if surface { "composited" } else { "host" }.into()),
                ],
            );
        }
        let size = output::physical_size(&self.output);
        crate::record::after_frame(state, self.backend.renderer(), size);
    }

    /// Shows the cursor clients asked for on the host window: a named shape, or no
    /// host cursor while it is hidden or a surface sash-wm draws itself.
    fn apply_cursor(&mut self, state: &Sash) {
        let image = state.cursor.image();
        let applied = (
            state.cursor.generation(),
            matches!(image, CursorImageStatus::Surface(_)),
        );
        if self.cursor_applied == Some(applied) {
            return;
        }
        self.cursor_applied = Some(applied);
        let window = self.backend.window();
        match image {
            CursorImageStatus::Named(icon) => {
                window.set_cursor(icon);
                window.set_cursor_visible(true);
            }
            CursorImageStatus::Hidden | CursorImageStatus::Surface(_) => {
                window.set_cursor_visible(false)
            }
        }
    }

    fn render(&mut self, state: &Sash) -> Result<FrameTimes, Box<dyn std::error::Error>> {
        self.apply_cursor(state);
        let start = Instant::now();
        // The scale or the transform changed while running (the Scale and Orientation
        // settings): the tracker places every element anew, all of it drawn again.
        let scale = state.output_scale();
        let transform = state.output_transform();
        if let OutputModeSource::Static {
            scale: was,
            transform: was_turned,
            ..
        } = self.damage.mode()
            && (was.x != scale || *was_turned != window_transform(transform))
        {
            self.damage = damage_tracker(self.backend.window_size(), scale, transform);
        }
        let age = self.backend.buffer_age().unwrap_or(0);
        if !self.split.is_empty() {
            return self.render_split(state, start, age);
        }
        let damage = {
            let (renderer, mut framebuffer) = self.backend.bind()?;
            let mut elements = render::cursor_elements(state, renderer, scale);
            elements.extend(render::output_elements(state, renderer, scale));
            let result = self.damage.render_output(
                renderer,
                &mut framebuffer,
                age,
                &elements,
                render::clear_color(state),
            )?;
            result.damage.cloned()
        };
        let rendered = Instant::now();
        #[cfg(debug_assertions)]
        match self.render_faults.swap() {
            Some(Injected::Fail) => return Err(Box::new(InjectedFault(Failure::Frame))),
            Some(Injected::ContextLost) => {
                return Err(Box::new(InjectedFault(Failure::ContextLost)));
            }
            None => {}
        }
        self.backend.submit(damage.as_deref())?;
        Ok(FrameTimes {
            render_us: (rendered - start).as_micros() as u64,
            submit_us: rendered.elapsed().as_micros() as u64,
        })
    }
}

impl Nested {
    /// The split window (debug builds, SASH_DEBUG_OUTPUTS): each monitor drawn in its
    /// own coordinates, moved to its slice and cut to it.
    fn render_split(
        &mut self,
        state: &Sash,
        start: Instant,
        age: usize,
    ) -> Result<FrameTimes, Box<dyn std::error::Error>> {
        use smithay::backend::renderer::element::utils::{
            CropRenderElement, Relocate, RelocateRenderElement,
        };
        let scale = state.output_scale();
        let window = self.backend.window_size();
        let count = 1 + self.split.len();
        let slice = slice_size(window, count);
        let damage = {
            let (renderer, mut framebuffer) = self.backend.bind()?;
            let mut elements = Vec::new();
            for m in 0..count {
                let x = slice.w * m as i32;
                let crop = smithay::utils::Rectangle::new((x, 0).into(), slice);
                let mut own = render::monitor_cursor_elements(state, renderer, m, scale);
                own.extend(render::monitor_elements(state, renderer, m, scale));
                elements.extend(own.into_iter().filter_map(|e| {
                    let moved = RelocateRenderElement::from_element(e, (x, 0), Relocate::Relative);
                    CropRenderElement::from_element(moved, scale, crop)
                }));
            }
            let result = self.damage.render_output(
                renderer,
                &mut framebuffer,
                age,
                &elements,
                render::clear_color(state),
            )?;
            result.damage.cloned()
        };
        let rendered = Instant::now();
        self.backend.submit(damage.as_deref())?;
        Ok(FrameTimes {
            render_us: (rendered - start).as_micros() as u64,
            submit_us: rendered.elapsed().as_micros() as u64,
        })
    }
}

/// How many outputs the window is split into: SASH_DEBUG_OUTPUTS (2 or 3) in debug
/// builds, else 1 (never compiled into release builds; tools/check-release.sh proves
/// it). Another value is ignored with a warning.
fn split_count() -> usize {
    #[cfg(debug_assertions)]
    if let Some(value) = std::env::var_os("SASH_DEBUG_OUTPUTS") {
        match value.to_str().and_then(|v| v.parse::<usize>().ok()) {
            Some(n @ 2..=3) => {
                tracing::warn!(
                    outputs = n,
                    "SASH_DEBUG_OUTPUTS: the window is split into outputs"
                );
                return n;
            }
            _ => tracing::warn!("SASH_DEBUG_OUTPUTS: 2 or 3; ignored"),
        }
    }
    1
}

/// One slice of a window split into `count` side by side (the last pixels of an
/// uneven width are left out).
fn slice_size(window: Size<i32, Physical>, count: usize) -> Size<i32, Physical> {
    (window.w / count.max(1) as i32, window.h).into()
}

/// Time spent drawing a frame and handing it to the host (buffer swap).
struct FrameTimes {
    render_us: u64,
    submit_us: u64,
}

impl FrameTimes {
    fn total_us(&self) -> u64 {
        self.render_us + self.submit_us
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The window's tracker: a plain output keeps the vertical flip it always had; a
    /// turned one draws with its inverse transform, then the flip (as matrices).
    #[test]
    fn the_window_transform_is_the_flip_after_the_turn() {
        assert_eq!(window_transform(Transform::Normal), Transform::Flipped180);
        for output in crate::output::TRANSFORMS {
            let draw = window_transform(output).invert();
            assert_eq!(
                draw.matrix(),
                Transform::Flipped180.matrix() * output.invert().matrix(),
                "{output:?}"
            );
            // The tracker's upright size is the output's.
            let size = Size::<i32, Physical>::from((800, 600));
            assert_eq!(
                draw.transform_size(size),
                output.invert().transform_size(size),
                "{output:?}"
            );
        }
    }
}
