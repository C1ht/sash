// SPDX-License-Identifier: Apache-2.0

//! Screen capture, the client side (owner, 2026-12-17; the shell only):
//! ext-image-copy-capture-v1 with the output and toplevel sources, as sash-wm serves
//! them to the shell's privileged connection. No Wayland type reaches the app: it
//! starts a capture of the screen or of a listed window with an id, gets each frame as
//! pixels (`ShellEvent::CaptureFrame`) and `CaptureStopped` when the source ends.
//!
//! - One wl_shm buffer per capture (ARGB8888, else XRGB8888), made again when the
//!   source's size changes. The next frame is asked for as soon as one arrived: sash-wm
//!   answers it when it draws a frame anyway, so a still screen sends nothing.
//! - The pixels are the user's screen: never logged; the app passes them on only to
//!   the stream the user chose.

use std::collections::HashMap;

use smithay_client_toolkit::{
    reexports::{
        client::{
            Connection, Dispatch, Proxy, QueueHandle, WEnum,
            globals::GlobalList,
            protocol::{wl_buffer::WlBuffer, wl_output::WlOutput, wl_shm},
        },
        protocols::ext::{
            foreign_toplevel_list::v1::client::ext_foreign_toplevel_handle_v1::ExtForeignToplevelHandleV1,
            image_capture_source::v1::client::{
                ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
                ext_image_capture_source_v1::ExtImageCaptureSourceV1,
                ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
            },
            image_copy_capture::v1::client::{
                ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
                ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1},
                ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
            },
        },
    },
    shm::raw::RawPool,
};

use super::{App, Event, Inner, ShellEvent, WindowKey};

/// The largest side of a capture buffer (pixels); larger sources are refused.
pub const MAX_SIDE: u32 = 16384;
/// Captures at once at most (sash-wm's own cap is 8).
pub const MAX_CAPTURES: usize = 8;

/// What a capture shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CaptureSource {
    /// The whole monitor.
    Screen,
    /// One window of the list, alone.
    Window(WindowKey),
}

/// One captured frame: `width` x `height` pixels, 4 bytes each in the order B, G, R,
/// A (or X), rows top to bottom with no padding. Its Debug shows the size only.
pub struct CaptureFrame {
    pub id: u32,
    pub width: u32,
    pub height: u32,
    /// Whether the fourth byte is alpha (ARGB8888) or unused (XRGB8888).
    pub alpha: bool,
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for CaptureFrame {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "CaptureFrame({}, {} x {})",
            self.id, self.width, self.height
        )
    }
}

/// The session a capture's objects belong to.
#[derive(Clone, Copy)]
pub(super) struct Tag(u32);

struct Buffer {
    pool: RawPool,
    buffer: WlBuffer,
    size: (u32, u32),
    format: wl_shm::Format,
}

struct Capture {
    session: ExtImageCopyCaptureSessionV1,
    source: ExtImageCaptureSourceV1,
    /// The constraints being received, and the ones last completed by `done`.
    size: Option<(u32, u32)>,
    formats: Vec<wl_shm::Format>,
    ready: Option<((u32, u32), wl_shm::Format)>,
    buffer: Option<Buffer>,
    frame: Option<ExtImageCopyCaptureFrameV1>,
}

impl Drop for Capture {
    fn drop(&mut self) {
        if let Some(f) = self.frame.take() {
            f.destroy();
        }
        if let Some(b) = self.buffer.take() {
            b.buffer.destroy();
        }
        self.session.destroy();
        self.source.destroy();
    }
}

#[derive(Default)]
pub(super) struct Captures {
    manager: Option<ExtImageCopyCaptureManagerV1>,
    outputs: Option<ExtOutputImageCaptureSourceManagerV1>,
    toplevels: Option<ExtForeignToplevelImageCaptureSourceManagerV1>,
    live: HashMap<u32, Capture>,
}

impl Captures {
    pub(super) fn bind<A: App>(globals: &GlobalList, qh: &QueueHandle<Inner<A>>) -> Self {
        Self {
            manager: globals.bind(qh, 1..=1, ()).ok(),
            outputs: globals.bind(qh, 1..=1, ()).ok(),
            toplevels: globals.bind(qh, 1..=1, ()).ok(),
            live: HashMap::new(),
        }
    }

    pub(super) fn available(&self) -> bool {
        self.manager.is_some() && self.outputs.is_some()
    }
}

impl<A: App> Inner<A> {
    /// Starts capture `id`; `CaptureStopped` follows at once when it cannot start.
    pub(super) fn start_capture(
        &mut self,
        id: u32,
        source: CaptureSource,
        output: Option<WlOutput>,
    ) {
        let qh = self.qh.clone();
        let made = (|| {
            if self.captures.live.contains_key(&id) || self.captures.live.len() >= MAX_CAPTURES {
                return None;
            }
            let manager = self.captures.manager.clone()?;
            let source = match source {
                CaptureSource::Screen => {
                    self.captures
                        .outputs
                        .as_ref()?
                        .create_source(&output?, &qh, ())
                }
                CaptureSource::Window(key) => {
                    let object = self
                        .windows
                        .iter()
                        .find(|(_, (k, _, _))| *k == key)
                        .map(|(o, _)| o.clone())?;
                    let handle = ExtForeignToplevelHandleV1::from_id(&self.conn, object).ok()?;
                    self.captures
                        .toplevels
                        .as_ref()?
                        .create_source(&handle, &qh, ())
                }
            };
            let session = manager.create_session(
                &source,
                ext_image_copy_capture_manager_v1::Options::empty(),
                &qh,
                Tag(id),
            );
            Some(Capture {
                session,
                source,
                size: None,
                formats: Vec::new(),
                ready: None,
                buffer: None,
                frame: None,
            })
        })();
        match made {
            Some(capture) => {
                self.captures.live.insert(id, capture);
            }
            None => self.tell(Event::Shell(ShellEvent::CaptureStopped { id })),
        }
    }

    pub(super) fn stop_capture(&mut self, id: u32) {
        self.captures.live.remove(&id);
    }

    /// Asks for the next frame of `id`, making its buffer first when needed.
    fn next_frame(&mut self, id: u32) -> bool {
        let qh = self.qh.clone();
        let shm = &self.shm;
        let Some(c) = self.captures.live.get_mut(&id) else {
            return false;
        };
        let Some((size, format)) = c.ready else {
            return true;
        };
        if c.frame.is_some() {
            return true;
        }
        if c.buffer
            .as_ref()
            .is_none_or(|b| b.size != size || b.format != format)
        {
            if let Some(old) = c.buffer.take() {
                old.buffer.destroy();
            }
            let bytes = size.0 as usize * size.1 as usize * 4;
            let Ok(mut pool) = RawPool::new(bytes, shm) else {
                return false;
            };
            let buffer = pool.create_buffer(
                0,
                size.0 as i32,
                size.1 as i32,
                size.0 as i32 * 4,
                format,
                (),
                &qh,
            );
            c.buffer = Some(Buffer {
                pool,
                buffer,
                size,
                format,
            });
        }
        let b = c.buffer.as_ref().unwrap();
        let frame = c.session.create_frame(&qh, Tag(id));
        frame.attach_buffer(&b.buffer);
        frame.damage_buffer(0, 0, size.0 as i32, size.1 as i32);
        frame.capture();
        c.frame = Some(frame);
        true
    }

    /// The source ended (or failed for good): the app hears it once.
    fn capture_ended(&mut self, id: u32) {
        if self.captures.live.remove(&id).is_some() {
            self.tell(Event::Shell(ShellEvent::CaptureStopped { id }));
        }
    }
}

impl<A: App> Dispatch<ExtImageCopyCaptureManagerV1, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &ExtImageCopyCaptureManagerV1,
        _: <ExtImageCopyCaptureManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<A: App> Dispatch<ExtOutputImageCaptureSourceManagerV1, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &ExtOutputImageCaptureSourceManagerV1,
        _: <ExtOutputImageCaptureSourceManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<A: App> Dispatch<ExtForeignToplevelImageCaptureSourceManagerV1, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &ExtForeignToplevelImageCaptureSourceManagerV1,
        _: <ExtForeignToplevelImageCaptureSourceManagerV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<A: App> Dispatch<ExtImageCaptureSourceV1, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &ExtImageCaptureSourceV1,
        _: <ExtImageCaptureSourceV1 as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<A: App> Dispatch<WlBuffer, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &WlBuffer,
        _: <WlBuffer as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        // release: the buffer is reused for the next frame only after `ready`.
    }
}

impl<A: App> Dispatch<ExtImageCopyCaptureSessionV1, Tag> for Inner<A> {
    fn event(
        inner: &mut Self,
        _: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        tag: &Tag,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event as E;
        let id = tag.0;
        let Some(c) = inner.captures.live.get_mut(&id) else {
            return;
        };
        match event {
            E::BufferSize { width, height } => {
                c.size = Some((width, height));
                c.formats.clear();
            }
            E::ShmFormat {
                format: WEnum::Value(f),
            } => c.formats.push(f),
            E::Done => {
                let format = [wl_shm::Format::Argb8888, wl_shm::Format::Xrgb8888]
                    .into_iter()
                    .find(|f| c.formats.contains(f));
                match (c.size, format) {
                    (Some(size), Some(format))
                        if size.0 > 0 && size.1 > 0 && size.0 <= MAX_SIDE && size.1 <= MAX_SIDE =>
                    {
                        c.ready = Some((size, format));
                        if !inner.next_frame(id) {
                            inner.capture_ended(id);
                        }
                    }
                    _ => inner.capture_ended(id),
                }
            }
            E::Stopped => inner.capture_ended(id),
            _ => {}
        }
    }
}

impl<A: App> Dispatch<ExtImageCopyCaptureFrameV1, Tag> for Inner<A> {
    fn event(
        inner: &mut Self,
        frame: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        tag: &Tag,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::{Event as E, FailureReason};
        let id = tag.0;
        let Some(c) = inner.captures.live.get_mut(&id) else {
            frame.destroy();
            return;
        };
        if c.frame.as_ref().map(|f| f.id()) != Some(frame.id()) {
            return;
        }
        match event {
            E::Ready => {
                if let Some(f) = c.frame.take() {
                    f.destroy();
                }
                let Some(b) = c.buffer.as_mut() else {
                    return;
                };
                let (w, h) = b.size;
                let bytes = w as usize * h as usize * 4;
                let pixels = b.pool.mmap()[..bytes].to_vec();
                let alpha = b.format == wl_shm::Format::Argb8888;
                if !inner.next_frame(id) {
                    inner.capture_ended(id);
                    return;
                }
                inner.tell(Event::Shell(ShellEvent::CaptureFrame(CaptureFrame {
                    id,
                    width: w,
                    height: h,
                    alpha,
                    pixels,
                })));
            }
            E::Failed { reason } => {
                if let Some(f) = c.frame.take() {
                    f.destroy();
                }
                match reason {
                    // The size changed: the new constraints came first (with `done`);
                    // ask again with a buffer of the new size.
                    WEnum::Value(FailureReason::BufferConstraints) => {
                        if !inner.next_frame(id) {
                            inner.capture_ended(id);
                        }
                    }
                    _ => inner.capture_ended(id),
                }
            }
            _ => {}
        }
    }
}
