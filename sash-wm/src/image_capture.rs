// SPDX-License-Identifier: Apache-2.0

//! Screen capture for the shell (owner, 2026-12-17; CLAUDE.md "Screenshots, X11 apps
//! and screen sharing"; docs/capture-x11-investigation.md, part 3, option A):
//! ext-image-copy-capture-v1 with ext-image-capture-source-v1's output and toplevel
//! sources, served by sash-wm itself (Smithay 0.7 has no server for them; the code is
//! wayland-protocols' generated server side).
//!
//! - Privileged: the three globals are visible to the shell's connection only (the
//!   proof is the privileged socket, as for layer-shell); binding one by guessing its
//!   name fails. The shell turns frames into the ScreenCast portal's PipeWire stream.
//! - Sources: the output (the whole monitor, as on screen, never the cursor) or one
//!   window (its surfaces, bar, outline and popups, never what covers it), named by the
//!   ext-foreign-toplevel-list handle the shell already holds. A window that goes away
//!   stops its sessions.
//! - Buffers: wl_shm only, ARGB8888 or XRGB8888 at the size the session announced
//!   (dmabuf is not offered yet). A frame whose buffer does not fit fails with
//!   buffer_constraints; a source whose size changed announces the new size first.
//! - Idle is 0 frames: a frame waits for the next frame sash-wm draws anyway. Only a
//!   session's first frame, or a frame asked for after the screen changed since the
//!   last one was delivered, asks for one frame.
//! - While the session is locked nothing is captured: frames wait (the stream stalls)
//!   and are served once the lock is gone; the lock screen is never in a frame.
//! - sash-wm counts the live sessions and tells the shell (sash_shell_v1.capture_sessions,
//!   version 18): the recording indicator follows sash-wm's count, not the shell's.
//! - Nothing of the pictures is logged or recorded; the recorder gets counts only.
//!
//! The drawing reuses the screenshot path (screenshot::take, render::shot_elements).

use std::{
    collections::HashMap,
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};

use smithay::{
    backend::renderer::gles::GlesRenderer,
    reexports::{
        wayland_protocols::ext::{
            foreign_toplevel_list::v1::server::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
            image_capture_source::v1::server::{
                ext_foreign_toplevel_image_capture_source_manager_v1::{
                    self, ExtForeignToplevelImageCaptureSourceManagerV1,
                },
                ext_image_capture_source_v1::{self, ExtImageCaptureSourceV1},
                ext_output_image_capture_source_manager_v1::{
                    self, ExtOutputImageCaptureSourceManagerV1,
                },
            },
            image_copy_capture::v1::server::{
                ext_image_copy_capture_cursor_session_v1::{
                    self, ExtImageCopyCaptureCursorSessionV1,
                },
                ext_image_copy_capture_frame_v1::{
                    self, ExtImageCopyCaptureFrameV1, FailureReason,
                },
                ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1},
                ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
            },
        },
        wayland_server::{
            Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource,
            backend::ClientId,
            protocol::{wl_buffer::WlBuffer, wl_output::Transform, wl_shm},
        },
    },
    utils::{Physical, Size},
    wayland::{foreign_toplevel_list::ForeignToplevelHandle, shm},
};

use crate::{
    layout::{Rect, WindowId},
    render::Shot,
    screenshot::Picture,
    state::Sash,
};

/// The sash_shell_v1 version that has capture_sessions.
pub const SHELL_VERSION: u32 = 18;
/// Live sessions at most; more are made and stopped at once.
pub const MAX_SESSIONS: usize = 8;
/// The shm formats offered (the picture is converted on the way).
const FORMATS: [wl_shm::Format; 2] = [wl_shm::Format::Argb8888, wl_shm::Format::Xrgb8888];

/// What a capture source names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    /// The monitor, as shown.
    Output,
    /// One window alone.
    Window(WindowId),
    /// A toplevel handle that no longer names a window: its sessions stop at once.
    Gone,
}

/// A session's id in [`ImageCapture::sessions`] (0: a cursor session's, always stopped).
pub struct SessionData(u64);

struct Session {
    resource: ExtImageCopyCaptureSessionV1,
    source: Source,
    /// The buffer size last announced.
    size: (i32, i32),
    /// The frame object, while it exists (one at a time: duplicate_frame).
    frame: Option<ExtImageCopyCaptureFrameV1>,
    /// A frame that asked to be captured and waits for a drawn frame.
    pending: Option<ExtImageCopyCaptureFrameV1>,
    /// Something was drawn since the last frame was delivered.
    dirty: bool,
    stopped: bool,
}

#[derive(Default)]
struct FrameState {
    buffer: Option<WlBuffer>,
    captured: bool,
    /// ready or failed was sent: the frame is inert.
    done: bool,
}

pub struct FrameData {
    session: u64,
    state: Mutex<FrameState>,
}

/// A frame to draw, then fill (`complete`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Job {
    pub session: u64,
    pub shot: Shot,
    /// Where the picture is cut from the drawn output (buffer pixels).
    pub cut: Rect,
}

#[derive(Default)]
pub struct ImageCapture {
    sessions: HashMap<u64, Session>,
    next: u64,
    /// The count last sent to the shells.
    sent: Option<u32>,
    /// Frames filled (tests, measurements).
    pub delivered: u64,
}

impl ImageCapture {
    /// The live (not stopped) sessions.
    pub fn live(&self) -> usize {
        self.sessions.values().filter(|s| !s.stopped).count()
    }

    /// Whether a frame waits for a drawn frame.
    pub fn is_pending(&self) -> bool {
        self.sessions.values().any(|s| s.pending.is_some())
    }
}

pub fn advertise(display: &DisplayHandle) {
    display.create_global::<Sash, ExtImageCopyCaptureManagerV1, ()>(1, ());
    display.create_global::<Sash, ExtOutputImageCaptureSourceManagerV1, ()>(1, ());
    display.create_global::<Sash, ExtForeignToplevelImageCaptureSourceManagerV1, ()>(1, ());
}

fn now_parts() -> (u32, u32, u32) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let secs = now.as_secs();
    ((secs >> 32) as u32, secs as u32, now.subsec_nanos())
}

fn send_constraints(resource: &ExtImageCopyCaptureSessionV1, size: (i32, i32)) {
    resource.buffer_size(size.0.max(1) as u32, size.1.max(1) as u32);
    for format in FORMATS {
        resource.shm_format(format);
    }
    resource.done();
}

/// Sends `failed` once; the frame is inert afterwards.
fn fail(frame: &ExtImageCopyCaptureFrameV1, reason: FailureReason) {
    let Some(data) = frame.data::<FrameData>() else {
        return;
    };
    let mut state = data.state.lock().unwrap();
    if state.done {
        return;
    }
    state.done = true;
    frame.failed(reason);
}

/// Copies `picture` (R, G, B, A bytes, premultiplied, no padding) into a wl_shm buffer
/// of `size` in ARGB8888 or XRGB8888 (B, G, R, A in memory). False if it does not fit.
fn fill(buffer: &WlBuffer, picture: &Picture) -> bool {
    shm::with_buffer_contents_mut(buffer, |ptr, len, data| {
        if data.width != picture.width
            || data.height != picture.height
            || data.stride < data.width * 4
            || !matches!(
                data.format,
                wl_shm::Format::Argb8888 | wl_shm::Format::Xrgb8888
            )
        {
            return false;
        }
        let (w, h, stride) = (
            data.width as usize,
            data.height as usize,
            data.stride as usize,
        );
        let start = data.offset.max(0) as usize;
        let needed = stride * (h - 1) + w * 4;
        if start.checked_add(needed).is_none_or(|end| end > len) {
            return false;
        }
        // SAFETY: the pool maps `len` bytes at `ptr`; the range was checked above.
        let bytes = unsafe { std::slice::from_raw_parts_mut(ptr.add(start), needed) };
        for y in 0..h {
            let src = &picture.pixels[y * w * 4..(y + 1) * w * 4];
            let dst = &mut bytes[y * stride..y * stride + w * 4];
            for (d, s) in dst
                .as_chunks_mut::<4>()
                .0
                .iter_mut()
                .zip(src.as_chunks::<4>().0)
            {
                d[0] = s[2];
                d[1] = s[1];
                d[2] = s[0];
                d[3] = s[3];
            }
        }
        true
    })
    .unwrap_or(false)
}

/// Whether a buffer may take a frame of `size`: shm, one of the formats, that size.
fn buffer_fits(buffer: &WlBuffer, size: (i32, i32)) -> bool {
    shm::with_buffer_contents(buffer, |_, _, data| {
        data.width == size.0
            && data.height == size.1
            && data.stride >= data.width * 4
            && matches!(
                data.format,
                wl_shm::Format::Argb8888 | wl_shm::Format::Xrgb8888
            )
    })
    .unwrap_or(false)
}

impl Sash {
    /// The output's size in buffer pixels, upright (Orientation: a portrait output
    /// is captured portrait, as screenshots are).
    fn capture_output_size(&self) -> Size<i32, Physical> {
        self.output
            .as_ref()
            .filter(|o| o.current_mode().is_some())
            .map(crate::output::physical_size)
            .unwrap_or_else(|| (1, 1).into())
    }

    /// What `source` covers now: the drawing and the cut. None when it cannot be drawn
    /// now (a window on a hidden workspace, off the output).
    fn capture_target(&self, source: Source) -> Option<(Shot, Rect)> {
        let size = self.capture_output_size();
        match source {
            Source::Output => Some((Shot::Screen, Rect::new(0, 0, size.w, size.h))),
            Source::Window(id) => self
                .window_shot_rect(id, size)
                .map(|cut| (Shot::Window(id), cut)),
            Source::Gone => None,
        }
    }

    /// The size a session of `source` announces: what it covers now, else (a hidden
    /// window) the window's own size.
    fn capture_size(&self, source: Source) -> (i32, i32) {
        if let Some((_, cut)) = self.capture_target(source) {
            return (cut.w, cut.h);
        }
        if let Source::Window(id) = source
            && let Some(m) = self.windows.by_id(id)
        {
            let g = m.window.geometry().size;
            return (g.w.max(1), g.h.max(1));
        }
        (1, 1)
    }

    /// Tells the shells the live count when it changed (and a newly bound shell, with
    /// `force`).
    pub fn capture_count_changed(&mut self) {
        let live = self.image_capture.live() as u32;
        if self.image_capture.sent == Some(live) {
            return;
        }
        self.image_capture.sent = Some(live);
        tracing::debug!(live, "capture sessions");
        record!(self, "capture_sessions", "live" => live as u64);
        for shell in self.window_list.shells_since(SHELL_VERSION) {
            shell.capture_sessions(live);
        }
    }

    /// Stops a session: `stopped`, its waiting frame fails.
    fn stop_session(&mut self, id: u64) {
        let Some(session) = self.image_capture.sessions.get_mut(&id) else {
            return;
        };
        if !session.stopped {
            session.stopped = true;
            session.resource.stopped();
        }
        if let Some(frame) = session.pending.take() {
            fail(&frame, FailureReason::Stopped);
        }
        self.capture_count_changed();
    }

    /// A window left the list: its sessions stop.
    pub fn capture_window_gone(&mut self, window: WindowId) {
        let ids: Vec<u64> = self
            .image_capture
            .sessions
            .iter()
            .filter(|(_, s)| s.source == Source::Window(window))
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            self.stop_session(id);
        }
    }

    /// After a drawn frame: every session saw a change; the waiting frames that can be
    /// served now become jobs (none while locked: they keep waiting). A source whose size
    /// changed announces it and fails its waiting frame (buffer_constraints).
    pub fn capture_jobs(&mut self) -> Vec<Job> {
        for session in self.image_capture.sessions.values_mut() {
            session.dirty = true;
        }
        if self.session_lock.active() || !self.image_capture.is_pending() {
            return Vec::new();
        }
        let ids: Vec<u64> = self
            .image_capture
            .sessions
            .iter()
            .filter(|(_, s)| s.pending.is_some() && !s.stopped)
            .map(|(id, _)| *id)
            .collect();
        let mut jobs = Vec::new();
        for id in ids {
            let source = self.image_capture.sessions[&id].source;
            let Some((shot, cut)) = self.capture_target(source) else {
                continue;
            };
            let session = self.image_capture.sessions.get_mut(&id).unwrap();
            if (cut.w, cut.h) != session.size {
                session.size = (cut.w, cut.h);
                send_constraints(&session.resource, session.size);
                if let Some(frame) = session.pending.take() {
                    fail(&frame, FailureReason::BufferConstraints);
                }
                continue;
            }
            jobs.push(Job {
                session: id,
                shot,
                cut,
            });
        }
        jobs
    }

    /// Fills a job's frame with its picture (or fails it) and sends ready.
    pub fn capture_complete(&mut self, job: Job, picture: Result<Picture, String>) {
        let Some(session) = self.image_capture.sessions.get_mut(&job.session) else {
            return;
        };
        let Some(frame) = session.pending.take() else {
            return;
        };
        session.dirty = false;
        let picture = match picture {
            Ok(p) => p,
            Err(err) => {
                tracing::warn!(%err, "capture: drawing failed");
                fail(&frame, FailureReason::Unknown);
                return;
            }
        };
        let Some(data) = frame.data::<FrameData>() else {
            return;
        };
        let mut state = data.state.lock().unwrap();
        if state.done {
            return;
        }
        let filled = state.buffer.as_ref().is_some_and(|b| fill(b, &picture));
        state.done = true;
        if !filled {
            frame.failed(FailureReason::BufferConstraints);
            return;
        }
        frame.transform(Transform::Normal);
        frame.damage(0, 0, picture.width, picture.height);
        let (hi, lo, nsec) = now_parts();
        frame.presentation_time(hi, lo, nsec);
        frame.ready();
        drop(state);
        self.image_capture.delivered += 1;
    }

    /// Tests (no renderer): serves the jobs with pictures from `paint`.
    #[cfg(test)]
    pub fn capture_frame_for_tests(&mut self, paint: impl Fn(&Job) -> Picture) {
        for job in self.capture_jobs() {
            let picture = paint(&job);
            self.capture_complete(job, Ok(picture));
        }
    }

    /// Tests: whether a frame waits.
    #[cfg(test)]
    pub fn capture_pending_for_tests(&self) -> bool {
        self.image_capture.is_pending()
    }

    fn new_session(
        &mut self,
        resource: New<ExtImageCopyCaptureSessionV1>,
        source: Source,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let too_many = self.image_capture.live() >= MAX_SESSIONS;
        self.image_capture.next += 1;
        let id = self.image_capture.next;
        let resource = data_init.init(resource, SessionData(id));
        let size = self.capture_size(source);
        send_constraints(&resource, size);
        let stopped = source == Source::Gone || too_many;
        if too_many {
            tracing::warn!(max = MAX_SESSIONS, "capture: too many sessions, stopped");
        }
        if stopped {
            resource.stopped();
        }
        self.image_capture.sessions.insert(
            id,
            Session {
                resource,
                source,
                size,
                frame: None,
                pending: None,
                dirty: true,
                stopped,
            },
        );
        self.capture_count_changed();
    }

    fn capture(&mut self, frame: &ExtImageCopyCaptureFrameV1, data: &FrameData) {
        let buffer = {
            let mut state = data.state.lock().unwrap();
            if state.captured {
                frame.post_error(
                    ext_image_copy_capture_frame_v1::Error::AlreadyCaptured,
                    "capture was already sent",
                );
                return;
            }
            let Some(buffer) = state.buffer.clone() else {
                frame.post_error(
                    ext_image_copy_capture_frame_v1::Error::NoBuffer,
                    "capture without attach_buffer",
                );
                return;
            };
            state.captured = true;
            buffer
        };
        let Some(session) = self.image_capture.sessions.get_mut(&data.session) else {
            fail(frame, FailureReason::Stopped);
            return;
        };
        if session.stopped {
            fail(frame, FailureReason::Stopped);
            return;
        }
        if !buffer_fits(&buffer, session.size) {
            fail(frame, FailureReason::BufferConstraints);
            return;
        }
        session.pending = Some(frame.clone());
        if session.dirty {
            self.request_redraw();
        }
    }
}

/// Serves the waiting frames with the backend's renderer, after a frame (called from
/// screenshot::serve, so both backends).
pub fn serve(state: &mut Sash, renderer: &mut GlesRenderer, size: Size<i32, Physical>) {
    if state.image_capture.sessions.is_empty() {
        return;
    }
    for job in state.capture_jobs() {
        let picture = crate::screenshot::take(renderer, state, size, job.shot, job.cut)
            .map_err(|e| e.to_string());
        state.capture_complete(job, picture);
    }
}

impl GlobalDispatch<ExtImageCopyCaptureManagerV1, ()> for Sash {
    fn bind(
        _: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<ExtImageCopyCaptureManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
        crate::limits::count_bind(dh, client);
    }

    fn can_view(client: Client, _: &()) -> bool {
        crate::trust::shell_only(&client)
    }
}

impl GlobalDispatch<ExtOutputImageCaptureSourceManagerV1, ()> for Sash {
    fn bind(
        _: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<ExtOutputImageCaptureSourceManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
        crate::limits::count_bind(dh, client);
    }

    fn can_view(client: Client, _: &()) -> bool {
        crate::trust::shell_only(&client)
    }
}

impl GlobalDispatch<ExtForeignToplevelImageCaptureSourceManagerV1, ()> for Sash {
    fn bind(
        _: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<ExtForeignToplevelImageCaptureSourceManagerV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
        crate::limits::count_bind(dh, client);
    }

    fn can_view(client: Client, _: &()) -> bool {
        crate::trust::shell_only(&client)
    }
}

impl Dispatch<ExtOutputImageCaptureSourceManagerV1, ()> for Sash {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtOutputImageCaptureSourceManagerV1,
        request: ext_output_image_capture_source_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let ext_output_image_capture_source_manager_v1::Request::CreateSource {
            source, ..
        } = request
        {
            // sash-wm drives one output: every wl_output names it.
            data_init.init(source, Source::Output);
        }
    }
}

impl Dispatch<ExtForeignToplevelImageCaptureSourceManagerV1, ()> for Sash {
    fn request(
        state: &mut Self,
        _: &Client,
        _: &ExtForeignToplevelImageCaptureSourceManagerV1,
        request: ext_foreign_toplevel_image_capture_source_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let ext_foreign_toplevel_image_capture_source_manager_v1::Request::CreateSource {
            source,
            toplevel_handle,
        } = request
        {
            let window = window_of_handle(state, &toplevel_handle);
            data_init.init(source, window.map_or(Source::Gone, Source::Window));
        }
    }
}

fn window_of_handle(state: &Sash, handle: &ExtForeignToplevelHandleV1) -> Option<WindowId> {
    let handle = ForeignToplevelHandle::from_resource(handle)?;
    if handle.is_closed() {
        return None;
    }
    state.window_list.window(&handle.identifier())
}

impl Dispatch<ExtImageCaptureSourceV1, Source> for Sash {
    fn request(
        _: &mut Self,
        _: &Client,
        _: &ExtImageCaptureSourceV1,
        _: ext_image_capture_source_v1::Request,
        _: &Source,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        // destroy only.
    }
}

impl Dispatch<ExtImageCopyCaptureManagerV1, ()> for Sash {
    fn request(
        state: &mut Self,
        _: &Client,
        manager: &ExtImageCopyCaptureManagerV1,
        request: ext_image_copy_capture_manager_v1::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        use ext_image_copy_capture_manager_v1::Request;
        match request {
            Request::CreateSession {
                session,
                source,
                options,
            } => {
                // paint_cursors is accepted; the cursor is never drawn into a frame
                // (known limit, as for screenshots).
                if ext_image_copy_capture_manager_v1::Options::from_bits(options.into()).is_none() {
                    manager.post_error(
                        ext_image_copy_capture_manager_v1::Error::InvalidOption,
                        "unknown option bits",
                    );
                    return;
                }
                let source = source.data::<Source>().copied().unwrap_or(Source::Gone);
                // A window that closed since its source was made.
                let source = match source {
                    Source::Window(id) if state.windows.by_id(id).is_none() => Source::Gone,
                    s => s,
                };
                state.new_session(session, source, data_init);
            }
            Request::CreatePointerCursorSession { session, .. } => {
                // Cursor sessions are not offered: their capture session stops at once.
                data_init.init(session, Mutex::new(false));
            }
            Request::Destroy => {}
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureCursorSessionV1, Mutex<bool>> for Sash {
    fn request(
        _: &mut Self,
        _: &Client,
        cursor: &ExtImageCopyCaptureCursorSessionV1,
        request: ext_image_copy_capture_cursor_session_v1::Request,
        taken: &Mutex<bool>,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let ext_image_copy_capture_cursor_session_v1::Request::GetCaptureSession { session } =
            request
        {
            let mut taken = taken.lock().unwrap();
            if *taken {
                cursor.post_error(
                    ext_image_copy_capture_cursor_session_v1::Error::DuplicateSession,
                    "get_capture_session sent twice",
                );
                return;
            }
            *taken = true;
            let session = data_init.init(session, SessionData(0));
            session.stopped();
        }
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, SessionData> for Sash {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ExtImageCopyCaptureSessionV1,
        request: ext_image_copy_capture_session_v1::Request,
        data: &SessionData,
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        if let ext_image_copy_capture_session_v1::Request::CreateFrame { frame } = request {
            let session = state.image_capture.sessions.get_mut(&data.0);
            if let Some(session) = &session
                && session.frame.as_ref().is_some_and(|f| f.is_alive())
            {
                resource.post_error(
                    ext_image_copy_capture_session_v1::Error::DuplicateFrame,
                    "a frame already exists",
                );
                return;
            }
            let frame = data_init.init(
                frame,
                FrameData {
                    session: data.0,
                    state: Mutex::new(FrameState::default()),
                },
            );
            if let Some(session) = state.image_capture.sessions.get_mut(&data.0) {
                session.frame = Some(frame);
            }
        }
    }

    fn destroyed(
        state: &mut Self,
        _: ClientId,
        _: &ExtImageCopyCaptureSessionV1,
        data: &SessionData,
    ) {
        if state.image_capture.sessions.remove(&data.0).is_some() {
            state.capture_count_changed();
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, FrameData> for Sash {
    fn request(
        state: &mut Self,
        _: &Client,
        frame: &ExtImageCopyCaptureFrameV1,
        request: ext_image_copy_capture_frame_v1::Request,
        data: &FrameData,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use ext_image_copy_capture_frame_v1::{Error, Request};
        match request {
            Request::AttachBuffer { buffer } => {
                let mut s = data.state.lock().unwrap();
                if s.captured {
                    frame.post_error(Error::AlreadyCaptured, "attach_buffer after capture");
                    return;
                }
                s.buffer = Some(buffer);
            }
            Request::DamageBuffer {
                x,
                y,
                width,
                height,
            } => {
                let s = data.state.lock().unwrap();
                if s.captured {
                    frame.post_error(Error::AlreadyCaptured, "damage_buffer after capture");
                    return;
                }
                if x < 0 || y < 0 || width <= 0 || height <= 0 {
                    frame.post_error(Error::InvalidBufferDamage, "invalid buffer damage");
                }
                // The whole buffer is written every frame, so the client's damage
                // needs no keeping.
            }
            Request::Capture => state.capture(frame, data),
            Request::Destroy => {}
            _ => {}
        }
    }

    fn destroyed(
        state: &mut Self,
        _: ClientId,
        frame: &ExtImageCopyCaptureFrameV1,
        data: &FrameData,
    ) {
        if let Some(session) = state.image_capture.sessions.get_mut(&data.session) {
            if session.pending.as_ref() == Some(frame) {
                session.pending = None;
            }
            if session.frame.as_ref() == Some(frame) {
                session.frame = None;
            }
        }
    }
}
