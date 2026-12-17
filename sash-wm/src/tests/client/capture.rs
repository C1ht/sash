// SPDX-License-Identifier: Apache-2.0

//! The test client's capture side (tests only): ext-image-copy-capture-v1 with the
//! output and toplevel sources, as the shell uses them for screen sharing.

use std::{collections::HashMap, os::fd::AsFd};

use wayland_client::{
    Connection, Dispatch, Proxy, QueueHandle, WEnum,
    backend::ObjectId,
    protocol::{wl_buffer::WlBuffer, wl_shm},
};
use wayland_protocols::ext::{
    image_capture_source::v1::client::{
        ext_foreign_toplevel_image_capture_source_manager_v1::ExtForeignToplevelImageCaptureSourceManagerV1,
        ext_image_capture_source_v1::ExtImageCaptureSourceV1,
        ext_output_image_capture_source_manager_v1::ExtOutputImageCaptureSourceManagerV1,
    },
    image_copy_capture::v1::client::{
        ext_image_copy_capture_cursor_session_v1::{self, ExtImageCopyCaptureCursorSessionV1},
        ext_image_copy_capture_frame_v1::{self, ExtImageCopyCaptureFrameV1},
        ext_image_copy_capture_manager_v1::{self, ExtImageCopyCaptureManagerV1},
        ext_image_copy_capture_session_v1::{self, ExtImageCopyCaptureSessionV1},
    },
};

use super::{Events, TestClient, buffer_file};

#[derive(Default)]
pub struct CaptureEvents {
    pub manager: Option<ExtImageCopyCaptureManagerV1>,
    pub outputs: Option<ExtOutputImageCaptureSourceManagerV1>,
    pub toplevels: Option<ExtForeignToplevelImageCaptureSourceManagerV1>,
    /// Per session: the constraints announced (size, shm formats), each `done` and
    /// `stopped`.
    pub sessions: HashMap<ObjectId, SessionSeen>,
    /// Per frame: what it got.
    pub frames: HashMap<ObjectId, FrameSeen>,
}

#[derive(Clone, Debug, Default)]
pub struct SessionSeen {
    pub size: Option<(u32, u32)>,
    pub formats: Vec<u32>,
    pub dones: u32,
    pub stopped: bool,
}

#[derive(Clone, Debug, Default)]
pub struct FrameSeen {
    pub damage: Vec<(i32, i32, i32, i32)>,
    pub ready: bool,
    pub failed: Option<u32>,
    pub presented: bool,
}

/// A frame with its buffer's file (to read what was written).
pub struct TestFrame {
    pub frame: ExtImageCopyCaptureFrameV1,
    /// Kept alive while the frame may write to it.
    #[allow(dead_code)]
    pub buffer: WlBuffer,
    pub file: std::fs::File,
}

impl TestClient {
    pub fn capture_manager(&self) -> Option<ExtImageCopyCaptureManagerV1> {
        self.events.capture.manager.clone()
    }

    /// A session of the output.
    pub fn capture_output(&mut self) -> ExtImageCopyCaptureSessionV1 {
        let qh = self.qh();
        let output = self.bind_output();
        let source = self
            .events
            .capture
            .outputs
            .as_ref()
            .expect("output source manager")
            .create_source(&output, &qh, ());
        let session = self
            .capture_manager()
            .expect("capture manager")
            .create_session(
                &source,
                ext_image_copy_capture_manager_v1::Options::empty(),
                &qh,
                (),
            );
        self.roundtrip();
        session
    }

    /// A session of the listed window titled `title`.
    pub fn capture_window(&mut self, title: &str) -> ExtImageCopyCaptureSessionV1 {
        let qh = self.qh();
        let (id, _) = self
            .events
            .shell
            .windows
            .iter()
            .find(|(_, w)| w.title == title && !w.closed)
            .expect("listed");
        let handle = self.events.shell.handles[id].clone();
        let source: ExtImageCaptureSourceV1 = self
            .events
            .capture
            .toplevels
            .as_ref()
            .expect("toplevel source manager")
            .create_source(&handle, &qh, ());
        let session = self
            .capture_manager()
            .expect("capture manager")
            .create_session(
                &source,
                ext_image_copy_capture_manager_v1::Options::empty(),
                &qh,
                (),
            );
        self.roundtrip();
        session
    }

    pub fn session_seen(&self, session: &ExtImageCopyCaptureSessionV1) -> SessionSeen {
        self.events
            .capture
            .sessions
            .get(&session.id())
            .cloned()
            .unwrap_or_default()
    }

    pub fn frame_seen(&self, frame: &TestFrame) -> FrameSeen {
        self.events
            .capture
            .frames
            .get(&frame.frame.id())
            .cloned()
            .unwrap_or_default()
    }

    /// A frame with an ARGB8888 shm buffer of `size`, damaged whole, captured.
    pub fn capture_frame(
        &mut self,
        session: &ExtImageCopyCaptureSessionV1,
        size: (i32, i32),
    ) -> TestFrame {
        let frame = self.new_frame(session, size);
        frame.frame.capture();
        self.roundtrip();
        frame
    }

    /// A frame with its buffer attached and damaged, not captured yet.
    pub fn new_frame(
        &mut self,
        session: &ExtImageCopyCaptureSessionV1,
        size: (i32, i32),
    ) -> TestFrame {
        let qh = self.qh();
        let (width, height) = size;
        let stride = width * 4;
        let bytes = stride * height;
        let file = buffer_file(bytes as u64);
        let pool =
            self.events
                .shm
                .as_ref()
                .expect("wl_shm")
                .create_pool(file.as_fd(), bytes, &qh, ());
        let buffer =
            pool.create_buffer(0, width, height, stride, wl_shm::Format::Argb8888, &qh, ());
        pool.destroy();
        let frame = session.create_frame(&qh, ());
        frame.attach_buffer(&buffer);
        frame.damage_buffer(0, 0, width, height);
        TestFrame {
            frame,
            buffer,
            file,
        }
    }
}

impl TestFrame {
    /// The buffer's bytes (B, G, R, A per pixel).
    pub fn bytes(&self) -> Vec<u8> {
        use std::os::unix::fs::FileExt;
        let len = self.file.metadata().unwrap().len() as usize;
        let mut out = vec![0; len];
        self.file.read_exact_at(&mut out, 0).unwrap();
        out
    }
}

macro_rules! no_events {
    ($($t:ty),*) => {$(
        impl Dispatch<$t, ()> for Events {
            fn event(
                _: &mut Self,
                _: &$t,
                _: <$t as Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }
    )*};
}

no_events!(
    ExtImageCopyCaptureManagerV1,
    ExtOutputImageCaptureSourceManagerV1,
    ExtForeignToplevelImageCaptureSourceManagerV1,
    ExtImageCaptureSourceV1
);

impl Dispatch<ExtImageCopyCaptureCursorSessionV1, ()> for Events {
    fn event(
        _: &mut Self,
        _: &ExtImageCopyCaptureCursorSessionV1,
        _: ext_image_copy_capture_cursor_session_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<ExtImageCopyCaptureSessionV1, ()> for Events {
    fn event(
        events: &mut Self,
        session: &ExtImageCopyCaptureSessionV1,
        event: ext_image_copy_capture_session_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_session_v1::Event;
        let seen = events.capture.sessions.entry(session.id()).or_default();
        match event {
            Event::BufferSize { width, height } => {
                seen.size = Some((width, height));
                seen.formats.clear();
            }
            Event::ShmFormat { format } => seen.formats.push(match format {
                WEnum::Value(f) => f as u32,
                WEnum::Unknown(u) => u,
            }),
            Event::Done => seen.dones += 1,
            Event::Stopped => seen.stopped = true,
            _ => {}
        }
    }
}

impl Dispatch<ExtImageCopyCaptureFrameV1, ()> for Events {
    fn event(
        events: &mut Self,
        frame: &ExtImageCopyCaptureFrameV1,
        event: ext_image_copy_capture_frame_v1::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use ext_image_copy_capture_frame_v1::Event;
        let seen = events.capture.frames.entry(frame.id()).or_default();
        match event {
            Event::Damage {
                x,
                y,
                width,
                height,
            } => seen.damage.push((x, y, width, height)),
            Event::PresentationTime { .. } => seen.presented = true,
            Event::Ready => seen.ready = true,
            Event::Failed { reason } => {
                seen.failed = Some(match reason {
                    WEnum::Value(r) => r as u32,
                    WEnum::Unknown(u) => u,
                })
            }
            _ => {}
        }
    }
}
