// SPDX-License-Identifier: Apache-2.0

//! The PipeWire producer of screen casts (owner, 2026-12-17; docs/plan.md, "Screen
//! sharing"): one video source node per cast, on a thread of its own running
//! PipeWire's loop, fed with the frames sash-wm captures for the shell.
//!
//! - Connected at the shell's start to the session's PipeWire (as the user, the way
//!   wpctl reaches it), and again when an app asks to share and it was not there or went
//!   away ([`SessionPipeWire`]: PipeWire may start after the shell, session_services.rs);
//!   none reachable: no sharing is offered.
//! - A cast's stream is a driving output stream of raw video, BGRA (or BGRx) at the
//!   capture's size, a variable frame rate up to 60; PipeWire allocates its buffers
//!   (memfd, mapped). The node id goes back through the `ready` callback (which wakes
//!   the shell's calloop loop) once the stream is ready (paused); an error answers None.
//! - Frames: only the newest frame per cast is kept (a slow PipeWire thread skips
//!   frames, never queues them); each one is copied into a dequeued buffer, which is
//!   queued at once. No buffer free: the frame is skipped. A new size renegotiates the
//!   format.
//! - Frames and node names are never logged; no app id reaches PipeWire.

use std::{
    cell::RefCell,
    collections::HashMap,
    rc::Rc,
    sync::{Arc, Mutex, mpsc},
    time::Duration,
};

use pipewire as pw;
use pw::spa;
use spa::pod::{ChoiceValue, Object, Pod, Property, Value, serialize::PodSerializer};
use spa::utils::{Choice, ChoiceEnum, ChoiceFlags, Fraction, Rectangle, SpaTypes};

use crate::screencast::Producer;

/// How long the shell waits at its start for PipeWire to answer.
const CONNECT_WAIT: Duration = Duration::from_secs(5);
/// The same when an app asks to share: the shell's main loop waits (PROPOSAL).
const AGAIN_WAIT: Duration = Duration::from_secs(1);
/// The frame rate a cast offers at most.
const MAX_FPS: u32 = 60;
/// Buffers per stream: at least, preferred, at most.
const BUFFERS: (i32, i32, i32) = (2, 4, 8);

type Ready = Box<dyn FnOnce(Option<u32>) + Send>;

enum Cmd {
    Open {
        cast: u64,
        width: u32,
        height: u32,
        ready: Ready,
    },
    /// The newest frame of the cast waits in `latest`.
    Frame(u64),
    Close(u64),
    Quit,
}

struct Latest {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

type Frames = Arc<Mutex<HashMap<u64, Latest>>>;

/// The PipeWire producer: commands go to its thread.
pub struct PipeWireProducer {
    tx: pw::channel::Sender<Cmd>,
    latest: Frames,
    /// Ends when PipeWire goes away.
    thread: std::thread::JoinHandle<()>,
}

impl PipeWireProducer {
    /// Starts the thread and connects to the session's PipeWire, or the one at socket
    /// `remote` (tests: a private daemon); None when it cannot within `wait`.
    fn connect(remote: Option<String>, wait: Duration) -> Option<Self> {
        let (tx, rx) = pw::channel::channel::<Cmd>();
        let latest: Frames = Arc::default();
        let (ok_tx, ok_rx) = mpsc::channel();
        let frames = latest.clone();
        let thread = std::thread::Builder::new()
            .name("sash-pipewire".into())
            .spawn(move || run(rx, frames, ok_tx, remote))
            .ok()?;
        match ok_rx.recv_timeout(wait) {
            Ok(true) => Some(Self { tx, latest, thread }),
            _ => {
                let _ = tx.send(Cmd::Quit);
                None
            }
        }
    }
}

impl Drop for PipeWireProducer {
    fn drop(&mut self) {
        let _ = self.tx.send(Cmd::Quit);
    }
}

impl Producer for PipeWireProducer {
    fn open(&mut self, cast: u64, width: u32, height: u32, ready: Ready) {
        if let Err(Cmd::Open { ready, .. }) = self.tx.send(Cmd::Open {
            cast,
            width,
            height,
            ready,
        }) {
            // The thread is gone (PipeWire went away): no stream.
            ready(None);
        }
    }

    fn frame(&mut self, cast: u64, width: u32, height: u32, pixels: &[u8]) {
        let was_waiting = self
            .latest
            .lock()
            .unwrap()
            .insert(
                cast,
                Latest {
                    width,
                    height,
                    pixels: pixels.to_vec(),
                },
            )
            .is_some();
        if !was_waiting {
            let _ = self.tx.send(Cmd::Frame(cast));
        }
    }

    fn close(&mut self, cast: u64) {
        self.latest.lock().unwrap().remove(&cast);
        let _ = self.tx.send(Cmd::Close(cast));
    }
}

/// The session's PipeWire, whenever it is there.
pub struct SessionPipeWire {
    remote: Option<String>,
    now: RefCell<Option<PipeWireProducer>>,
}

impl SessionPipeWire {
    /// The session's, or the one at socket `remote` (tests).
    pub fn connect(remote: Option<String>) -> Self {
        let now = PipeWireProducer::connect(remote.clone(), CONNECT_WAIT);
        Self {
            remote,
            now: RefCell::new(now),
        }
    }
}

impl Producer for SessionPipeWire {
    fn open(&mut self, cast: u64, width: u32, height: u32, ready: Ready) {
        match self.now.get_mut() {
            Some(p) => p.open(cast, width, height, ready),
            None => ready(None),
        }
    }

    fn frame(&mut self, cast: u64, width: u32, height: u32, pixels: &[u8]) {
        if let Some(p) = self.now.get_mut() {
            p.frame(cast, width, height, pixels);
        }
    }

    fn close(&mut self, cast: u64) {
        if let Some(p) = self.now.get_mut() {
            p.close(cast);
        }
    }

    /// Asked before each share is offered: connects if there is no connection.
    fn can_stream(&self) -> bool {
        let mut now = self.now.borrow_mut();
        if now.as_ref().is_none_or(|p| p.thread.is_finished()) {
            *now = PipeWireProducer::connect(self.remote.clone(), AGAIN_WAIT);
        }
        now.is_some()
    }
}

/// A cast's stream and what it negotiated.
struct Cast {
    stream: pw::stream::StreamRc,
    _listener: pw::stream::StreamListener<()>,
    shared: Rc<RefCell<Shared>>,
}

struct Shared {
    /// The size the format offers.
    size: (u32, u32),
    /// Answered once: the node id, or None.
    ready: Option<Ready>,
}

fn serialize(object: Object) -> Option<Vec<u8>> {
    PodSerializer::serialize(std::io::Cursor::new(Vec::new()), &Value::Object(object))
        .ok()
        .map(|(cursor, _)| cursor.into_inner())
}

/// Raw video, BGRA or BGRx, at `size`, a variable rate up to MAX_FPS.
fn format(size: (u32, u32)) -> Option<Vec<u8>> {
    use spa::param::{
        ParamType,
        format::{FormatProperties, MediaSubtype, MediaType},
        video::VideoFormat,
    };
    serialize(spa::pod::object!(
        SpaTypes::ObjectParamFormat,
        ParamType::EnumFormat,
        spa::pod::property!(FormatProperties::MediaType, Id, MediaType::Video),
        spa::pod::property!(FormatProperties::MediaSubtype, Id, MediaSubtype::Raw),
        spa::pod::property!(
            FormatProperties::VideoFormat,
            Choice,
            Enum,
            Id,
            VideoFormat::BGRA,
            VideoFormat::BGRA,
            VideoFormat::BGRx
        ),
        spa::pod::property!(
            FormatProperties::VideoSize,
            Rectangle,
            Rectangle {
                width: size.0,
                height: size.1
            }
        ),
        spa::pod::property!(
            FormatProperties::VideoFramerate,
            Fraction,
            Fraction { num: 0, denom: 1 }
        ),
        spa::pod::property!(
            FormatProperties::VideoMaxFramerate,
            Choice,
            Range,
            Fraction,
            Fraction {
                num: MAX_FPS,
                denom: 1
            },
            Fraction { num: 1, denom: 1 },
            Fraction {
                num: MAX_FPS,
                denom: 1
            }
        ),
    ))
}

/// The buffers for `size`: one memfd block of 4 bytes a pixel, rows unpadded.
fn buffers(size: (u32, u32)) -> Option<Vec<u8>> {
    let stride = size.0 as i32 * 4;
    let memfd = 1i32 << spa::sys::SPA_DATA_MemFd;
    serialize(Object {
        type_: SpaTypes::ObjectParamBuffers.as_raw(),
        id: spa::param::ParamType::Buffers.as_raw(),
        properties: vec![
            Property::new(
                spa::sys::SPA_PARAM_BUFFERS_buffers,
                Value::Choice(ChoiceValue::Int(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Range {
                        default: BUFFERS.1,
                        min: BUFFERS.0,
                        max: BUFFERS.2,
                    },
                ))),
            ),
            Property::new(spa::sys::SPA_PARAM_BUFFERS_blocks, Value::Int(1)),
            Property::new(
                spa::sys::SPA_PARAM_BUFFERS_size,
                Value::Int(stride * size.1 as i32),
            ),
            Property::new(spa::sys::SPA_PARAM_BUFFERS_stride, Value::Int(stride)),
            Property::new(
                spa::sys::SPA_PARAM_BUFFERS_dataType,
                Value::Choice(ChoiceValue::Int(Choice(
                    ChoiceFlags::empty(),
                    ChoiceEnum::Flags {
                        default: memfd,
                        flags: vec![memfd],
                    },
                ))),
            ),
        ],
    })
}

fn run(
    rx: pw::channel::Receiver<Cmd>,
    latest: Frames,
    ok: mpsc::Sender<bool>,
    remote: Option<String>,
) {
    pw::init();
    let Ok(mainloop) = pw::main_loop::MainLoopRc::new(None) else {
        let _ = ok.send(false);
        return;
    };
    let Ok(context) = pw::context::ContextRc::new(&mainloop, None) else {
        let _ = ok.send(false);
        return;
    };
    let props = remote.map(|r| pw::properties::properties! { *pw::keys::REMOTE_NAME => r });
    let Ok(core) = context.connect_rc(props) else {
        let _ = ok.send(false);
        return;
    };
    let casts: Rc<RefCell<HashMap<u64, Cast>>> = Rc::default();
    // PipeWire going away ends the loop: every stream ends with it.
    let quit = mainloop.clone();
    let _core_listener = core
        .add_listener_local()
        .error(move |id, _seq, _res, _message| {
            if id == pw::core::PW_ID_CORE {
                quit.quit();
            }
        })
        .register();
    let loop_ = mainloop.clone();
    let streams = casts.clone();
    let _attached = rx.attach(mainloop.loop_(), move |cmd| match cmd {
        Cmd::Open {
            cast,
            width,
            height,
            ready,
        } => match open(&core, (width, height), ready) {
            Ok(c) => {
                streams.borrow_mut().insert(cast, c);
            }
            Err(ready) => ready(None),
        },
        Cmd::Frame(cast) => {
            let Some(frame) = latest.lock().unwrap().remove(&cast) else {
                return;
            };
            if let Some(c) = streams.borrow().get(&cast) {
                send_frame(c, frame);
            }
        }
        Cmd::Close(cast) => {
            if let Some(c) = streams.borrow_mut().remove(&cast) {
                let _ = c.stream.disconnect();
            }
        }
        Cmd::Quit => loop_.quit(),
    });
    let _ = ok.send(true);
    mainloop.run();
    // Ended (quit, or PipeWire went away): casts still waiting get no node.
    for (_, c) in casts.borrow_mut().drain() {
        if let Some(ready) = c.shared.borrow_mut().ready.take() {
            ready(None);
        }
        let _ = c.stream.disconnect();
    }
}

/// A new stream for a cast of `size`; the callback back when it cannot be made.
fn open(core: &pw::core::CoreRc, size: (u32, u32), ready: Ready) -> Result<Cast, Ready> {
    let props = pw::properties::properties! {
        *pw::keys::MEDIA_CLASS => "Video/Source",
        *pw::keys::MEDIA_TYPE => "Video",
        *pw::keys::MEDIA_CATEGORY => "Capture",
        *pw::keys::MEDIA_ROLE => "Screen",
        *pw::keys::NODE_NAME => "sash-screencast",
    };
    let Ok(stream) = pw::stream::StreamRc::new(core.clone(), "sash-screencast", props) else {
        return Err(ready);
    };
    let shared = Rc::new(RefCell::new(Shared {
        size,
        ready: Some(ready),
    }));
    let on_state = shared.clone();
    let on_param = shared.clone();
    let listener = stream
        .add_local_listener_with_user_data(())
        .state_changed(move |stream, _, _, new| match new {
            pw::stream::StreamState::Paused | pw::stream::StreamState::Streaming => {
                if let Some(ready) = on_state.borrow_mut().ready.take() {
                    ready(Some(stream.node_id()));
                }
            }
            pw::stream::StreamState::Error(_) => {
                if let Some(ready) = on_state.borrow_mut().ready.take() {
                    ready(None);
                }
            }
            _ => {}
        })
        .param_changed(move |stream, _, id, param| {
            if param.is_none() || id != spa::param::ParamType::Format.as_raw() {
                return;
            }
            let size = on_param.borrow().size;
            if let Some(bytes) = buffers(size)
                && let Some(pod) = Pod::from_bytes(&bytes)
            {
                let _ = stream.update_params(&mut [pod]);
            }
        })
        .register();
    let Ok(listener) = listener else {
        let ready = shared.borrow_mut().ready.take();
        return Err(ready.unwrap_or_else(|| Box::new(|_| {})));
    };
    let Some(bytes) = format(size) else {
        let ready = shared.borrow_mut().ready.take();
        return Err(ready.unwrap_or_else(|| Box::new(|_| {})));
    };
    let Some(pod) = Pod::from_bytes(&bytes) else {
        let ready = shared.borrow_mut().ready.take();
        return Err(ready.unwrap_or_else(|| Box::new(|_| {})));
    };
    let flags = pw::stream::StreamFlags::DRIVER
        | pw::stream::StreamFlags::ALLOC_BUFFERS
        | pw::stream::StreamFlags::MAP_BUFFERS;
    if stream
        .connect(spa::utils::Direction::Output, None, flags, &mut [pod])
        .is_err()
    {
        let ready = shared.borrow_mut().ready.take();
        return Err(ready.unwrap_or_else(|| Box::new(|_| {})));
    }
    Ok(Cast {
        stream,
        _listener: listener,
        shared,
    })
}

/// Copies `frame` into a free buffer of the cast's stream and queues it; a new size
/// renegotiates the format first (that frame is skipped).
fn send_frame(c: &Cast, frame: Latest) {
    let size = (frame.width, frame.height);
    if size != c.shared.borrow().size {
        c.shared.borrow_mut().size = size;
        if let Some(bytes) = format(size)
            && let Some(pod) = Pod::from_bytes(&bytes)
        {
            let _ = c.stream.update_params(&mut [pod]);
        }
        return;
    }
    if c.stream.state() != pw::stream::StreamState::Streaming {
        return;
    }
    let Some(mut buffer) = c.stream.dequeue_buffer() else {
        return;
    };
    let datas = buffer.datas_mut();
    let Some(data) = datas.first_mut() else {
        return;
    };
    let stride = frame.width as i32 * 4;
    let written = match data.data() {
        Some(dst) => {
            let n = dst.len().min(frame.pixels.len());
            dst[..n].copy_from_slice(&frame.pixels[..n]);
            n
        }
        None => 0,
    };
    let chunk = data.chunk_mut();
    *chunk.offset_mut() = 0;
    *chunk.stride_mut() = stride;
    *chunk.size_mut() = written as u32;
    // Dropping the buffer queues it.
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A private PipeWire daemon (never the session's): a throwaway configuration and
    /// runtime folder, started and killed by its PID. The producer connects to its
    /// socket, a cast's stream gets a node id, frames of two sizes go through, and
    /// closing ends it. Run: `cargo test -p sash-shell -- --ignored a_private_pipewire`.
    #[test]
    #[ignore = "starts a private pipewire daemon (/usr/bin/pipewire)"]
    fn a_private_pipewire_gets_a_node() {
        use std::os::unix::fs::PermissionsExt;
        let bin = ["/usr/bin/pipewire", "/usr/sbin/pipewire"]
            .into_iter()
            .find(|p| std::path::Path::new(p).exists())
            .expect("pipewire installed");
        let dir = std::env::temp_dir().join(format!("sash-pw-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        let conf = dir.join("test.conf");
        std::fs::write(
            &conf,
            "context.properties = { core.daemon = true core.name = sash-pw-test }\n\
             context.spa-libs = { support.* = support/libspa-support }\n\
             context.modules = [\n\
               { name = libpipewire-module-protocol-native }\n\
               { name = libpipewire-module-client-node }\n\
               { name = libpipewire-module-adapter }\n\
               { name = libpipewire-module-access }\n\
             ]\n",
        )
        .unwrap();
        let socket = dir.join("sash-pw-test");
        // The shell is there before PipeWire: no sharing yet.
        let mut p = SessionPipeWire::connect(Some(socket.display().to_string()));
        assert!(!p.can_stream());
        let mut daemon = std::process::Command::new(bin)
            .arg("-c")
            .arg(&conf)
            .env_clear()
            .env("XDG_RUNTIME_DIR", &dir)
            .env("PIPEWIRE_RUNTIME_DIR", &dir)
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("pipewire started");
        let pid = daemon.id();
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while !socket.exists() {
            assert!(std::time::Instant::now() < deadline, "the private socket");
            std::thread::sleep(Duration::from_millis(20));
        }
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert!(p.can_stream(), "connected to the private daemon");
            let (tx, rx) = mpsc::channel();
            p.open(7, 64, 32, Box::new(move |node| tx.send(node).unwrap()));
            let node = rx.recv_timeout(Duration::from_secs(5)).expect("an answer");
            assert!(node.is_some_and(|n| n > 0), "a node id: {node:?}");
            p.frame(7, 64, 32, &vec![9; 64 * 32 * 4]);
            p.frame(7, 32, 16, &vec![9; 32 * 16 * 4]);
            p.close(7);
        }));
        // Killed by the PID recorded at its start.
        assert_eq!(daemon.id(), pid);
        let _ = daemon.kill();
        let _ = daemon.wait();
        let _ = std::fs::remove_dir_all(&dir);
        // It went away: seen, and no sharing again.
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while result.is_ok() && p.can_stream() {
            assert!(std::time::Instant::now() < deadline, "seen that it is gone");
            std::thread::sleep(Duration::from_millis(20));
        }
        result.unwrap();
    }

    /// The pods PipeWire is offered parse back as pods.
    #[test]
    fn the_format_and_buffers_are_pods() {
        for size in [(1, 1), (800, 600), (5120, 1440)] {
            let f = format(size).expect("a format");
            assert!(Pod::from_bytes(&f).is_some());
            let b = buffers(size).expect("buffers");
            assert!(Pod::from_bytes(&b).is_some());
        }
    }
}
