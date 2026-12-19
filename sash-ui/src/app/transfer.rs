// SPDX-License-Identifier: Apache-2.0

//! The clipboard and drag and drop, the client side (wl_data_device_manager version
//! 3, as sash-wm serves it, CLAUDE.md "Clipboard and drag and drop (M10)"). No Wayland
//! type reaches the app: it offers data as `Transfer` (MIME types with their bytes),
//! asks to paste with the MIME types it takes, and gets what arrives as events.
//!
//! - Writing what the app offers happens on a short-lived thread per request (a
//!   reader that is slow never blocks the window); at most WRITERS run at once, past
//!   that a request's pipe is closed at once (the reader sees the end).
//! - Reading what arrives happens on a thread too, through a socket with a deadline
//!   (READ_TIMEOUT) and a size cap (MAX_BYTES); the result comes back to the loop
//!   through a channel. What arrives is untrusted: the app gets bytes, never a parsed
//!   path, and nothing of it is logged.
//! - Offers keep at most MAX_MIMES MIME types of at most MAX_MIME bytes each (sash-wm's
//!   own limits).

use std::{
    io::{Read, Write},
    os::{
        fd::{AsFd, OwnedFd},
        unix::net::UnixStream,
    },
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::Duration,
};

use smithay_client_toolkit::reexports::{
    calloop::channel,
    client::{
        Connection, Dispatch, Proxy, QueueHandle, WEnum,
        backend::ObjectId,
        event_created_child,
        protocol::{
            wl_data_device::{self, WlDataDevice},
            wl_data_device_manager::{self, DndAction, WlDataDeviceManager},
            wl_data_offer::{self, WlDataOffer},
            wl_data_source::{self, WlDataSource},
            wl_shm,
            wl_surface::WlSurface,
        },
    },
};

use smithay_client_toolkit::reexports::protocols::wp::viewporter::client::wp_viewport::WpViewport;
use smithay_client_toolkit::shm::slot::Buffer;

use super::{App, Event, Inner, SurfaceId};

/// The most bytes one paste or drop may bring.
pub const MAX_BYTES: usize = 4 * 1024 * 1024;
/// A paste or drop not complete this long after it was asked for brings nothing.
pub const READ_TIMEOUT: Duration = Duration::from_secs(5);
/// Writer threads at once.
const WRITERS: usize = 8;
const MAX_MIMES: usize = 32;
const MAX_MIME: usize = 256;

/// Data the app offers: each MIME type with its bytes, in the order of preference.
/// Its Debug shows the types and lengths only (the bytes may be file paths).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Transfer {
    pub data: Vec<(String, Vec<u8>)>,
}

impl std::fmt::Debug for Transfer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Transfer(")?;
        for (i, (mime, bytes)) in self.data.iter().enumerate() {
            if i > 0 {
                f.write_str(", ")?;
            }
            write!(f, "{mime}: {} bytes", bytes.len())?;
        }
        f.write_str(")")
    }
}

/// The picture that follows the pointer during a drag (a wl_surface with the
/// dnd_icon role): premultiplied RGBA as a `Canvas` draws it, `width` x `height`
/// buffer pixels for a picture of `size` logical pixels at `scale` (Scale S2: a
/// fractional scale is shown through a viewport, a whole one as the buffer scale).
/// `hotspot` is the point of the picture (logical, from its top left) that sits under
/// the pointer. Its Debug shows the size only.
#[derive(Clone, PartialEq)]
pub struct DragIcon {
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub size: (i32, i32),
    pub scale: f64,
    pub hotspot: (i32, i32),
}

impl std::fmt::Debug for DragIcon {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "DragIcon({} x {} at {}, hotspot {:?})",
            self.width, self.height, self.scale, self.hotspot
        )
    }
}

impl DragIcon {
    /// Draws `ui` (sized to `size`, logical) into a drag picture at `scale` (the
    /// surface's, `Ctl::scale`; anything not finite or under 1 is 1). None for an empty
    /// size.
    pub fn from_ui(
        ui: &mut crate::ui::Ui,
        size: (i32, i32),
        scale: f64,
        hotspot: (i32, i32),
    ) -> Option<Self> {
        let scale = if scale.is_finite() && scale >= 1.0 {
            scale
        } else {
            1.0
        };
        if size.0 <= 0 || size.1 <= 0 {
            return None;
        }
        ui.set_scale(scale as f32);
        ui.set_transparent();
        ui.resize(size.0, size.1);
        let (width, height) = super::scaling::buffer_size((size.0 as u32, size.1 as u32), scale);
        let mut pixels = vec![0u8; (width * height * 4) as usize];
        let mut canvas = crate::canvas::Canvas::new(
            &mut pixels,
            width,
            height,
            crate::geometry::Rect::sized(width as i32, height as i32),
        )?
        .with_scale(scale as f32);
        canvas.clear();
        ui.draw(&mut canvas);
        Some(Self {
            pixels,
            width,
            height,
            size,
            scale,
            hotspot,
        })
    }
}

/// Bytes that arrived from another client (a paste or a drop): untrusted; its Debug
/// shows the MIME type and the length only.
#[derive(Clone, PartialEq, Eq)]
pub struct Received {
    pub mime: String,
    pub bytes: Vec<u8>,
}

impl std::fmt::Debug for Received {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Received({}, {} bytes)", self.mime, self.bytes.len())
    }
}

/// What a drop does with the data.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DropAction {
    Copy,
    Move,
}

impl DropAction {
    fn of(a: DndAction) -> Option<Self> {
        if a.contains(DndAction::Move) {
            Some(DropAction::Move)
        } else if a.contains(DndAction::Copy) {
            Some(DropAction::Copy)
        } else {
            None
        }
    }

    fn bits(self) -> DndAction {
        match self {
            DropAction::Copy => DndAction::Copy,
            DropAction::Move => DndAction::Move,
        }
    }
}

/// What the reading threads bring back.
pub(super) enum Arrived {
    Pasted {
        tag: u64,
        data: Option<Received>,
    },
    Dropped {
        offer: ObjectId,
        surface: SurfaceId,
        at: (f64, f64),
        action: DropAction,
        data: Option<Received>,
    },
}

/// A drag over one of the app's surfaces.
struct Over {
    offer: WlDataOffer,
    surface: SurfaceId,
    serial: u32,
    at: (f64, f64),
    /// The MIME type accepted (None: refused).
    mime: Option<String>,
    /// The action the compositor chose (its `action` event).
    action: Option<DropAction>,
}

struct Source {
    data: Arc<Transfer>,
    drag: bool,
    action: Option<DropAction>,
}

pub(super) struct Transfers {
    manager: Option<WlDataDeviceManager>,
    device: Option<WlDataDevice>,
    /// MIME types of live offers (from their `offer` events).
    offers: std::collections::HashMap<ObjectId, Vec<String>>,
    selection: Option<WlDataOffer>,
    over: Option<Over>,
    /// Offers being read after a drop (finished once read).
    dropping: std::collections::HashMap<ObjectId, WlDataOffer>,
    sources: std::collections::HashMap<ObjectId, Source>,
    clipboard: Option<WlDataSource>,
    /// The MIME types the app takes in a drop, in its order of preference.
    accept: Vec<String>,
    writers: Arc<AtomicUsize>,
    arrived: channel::Sender<Arrived>,
    /// The drag picture's surface, buffer and viewport (a fractional scale) while the
    /// app's drag lasts.
    icon: Option<(WlSurface, Buffer, Option<WpViewport>)>,
}

impl Transfers {
    pub(super) fn new(
        manager: Option<WlDataDeviceManager>,
        arrived: channel::Sender<Arrived>,
    ) -> Self {
        Self {
            manager,
            device: None,
            offers: Default::default(),
            selection: None,
            over: None,
            dropping: Default::default(),
            sources: Default::default(),
            clipboard: None,
            accept: Vec::new(),
            writers: Arc::new(AtomicUsize::new(0)),
            arrived,
            icon: None,
        }
    }

    pub(super) fn bind<A: App>(
        globals: &smithay_client_toolkit::reexports::client::globals::GlobalList,
        qh: &QueueHandle<Inner<A>>,
    ) -> Option<WlDataDeviceManager> {
        globals
            .bind::<WlDataDeviceManager, _, _>(qh, 3..=3, ())
            .ok()
    }

    /// The seat's data device (once the seat is known).
    pub(super) fn seat<A: App>(
        &mut self,
        seat: &smithay_client_toolkit::reexports::client::protocol::wl_seat::WlSeat,
        qh: &QueueHandle<Inner<A>>,
    ) {
        if self.device.is_none()
            && let Some(m) = &self.manager
        {
            self.device = Some(m.get_data_device(seat, qh, ()));
        }
    }

    fn mimes(&self, offer: &WlDataOffer) -> &[String] {
        self.offers.get(&offer.id()).map_or(&[], Vec::as_slice)
    }

    /// The first of `wanted` that `offer` has.
    fn pick(&self, offer: &WlDataOffer, wanted: &[String]) -> Option<String> {
        let have = self.mimes(offer);
        wanted.iter().find(|w| have.contains(w)).cloned()
    }

    /// The drag picture goes (its drag ended, or a new one starts).
    fn drop_icon(&mut self) {
        if let Some((surface, buffer, viewport)) = self.icon.take() {
            if let Some(v) = viewport {
                v.destroy();
            }
            surface.destroy();
            drop(buffer);
        }
    }

    fn forget(&mut self, offer: &WlDataOffer) {
        self.offers.remove(&offer.id());
        offer.destroy();
    }

    /// Reads `mime` of `offer` on a thread; `done` makes the message for the loop.
    fn receive(
        &self,
        conn: &Connection,
        offer: &WlDataOffer,
        mime: String,
        done: impl FnOnce(Option<Received>) -> Arrived + Send + 'static,
    ) {
        let Ok((ours, theirs)) = UnixStream::pair() else {
            let _ = self.arrived.send(done(None));
            return;
        };
        offer.receive(mime.clone(), theirs.as_fd());
        let _ = conn.flush();
        drop(theirs);
        let tx = self.arrived.clone();
        let spawned = std::thread::Builder::new()
            .name("sash-ui-receive".into())
            .spawn(move || {
                let deadline = std::time::Instant::now() + READ_TIMEOUT;
                let mut bytes = Vec::new();
                let mut chunk = [0u8; 16 * 1024];
                let mut ok = true;
                loop {
                    // One deadline for the whole read, not per chunk.
                    let left = deadline.saturating_duration_since(std::time::Instant::now());
                    if left.is_zero() || ours.set_read_timeout(Some(left)).is_err() {
                        ok = false;
                        break;
                    }
                    match (&ours).read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => {
                            if bytes.len() + n > MAX_BYTES {
                                ok = false;
                                break;
                            }
                            bytes.extend_from_slice(&chunk[..n]);
                        }
                        Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                        Err(_) => {
                            ok = false;
                            break;
                        }
                    }
                }
                let _ = tx.send(done(ok.then_some(Received { mime, bytes })));
            });
        if spawned.is_err() {
            // No thread: nothing arrives (the app is told so).
        }
    }

    /// Writes `bytes` to `fd` on a thread (at most WRITERS at once).
    fn send(&self, fd: OwnedFd, bytes: Vec<u8>) {
        if self.writers.fetch_add(1, Ordering::AcqRel) >= WRITERS {
            self.writers.fetch_sub(1, Ordering::AcqRel);
            return; // fd dropped: closed.
        }
        let writers = self.writers.clone();
        let spawned = std::thread::Builder::new()
            .name("sash-ui-send".into())
            .spawn(move || {
                let mut file = std::fs::File::from(fd);
                let _ = file.write_all(&bytes);
                drop(file);
                writers.fetch_sub(1, Ordering::AcqRel);
            });
        if spawned.is_err() {
            self.writers.fetch_sub(1, Ordering::AcqRel);
        }
    }
}

impl<A: App> Inner<A> {
    pub(super) fn set_clipboard(&mut self, transfer: Transfer) {
        let (Some(manager), Some(device), Some(serial)) = (
            self.transfers.manager.clone(),
            self.transfers.device.clone(),
            self.serial,
        ) else {
            return;
        };
        let source = manager.create_data_source(&self.qh, ());
        for (mime, _) in transfer.data.iter().take(MAX_MIMES) {
            source.offer(mime.clone());
        }
        self.transfers.sources.insert(
            source.id(),
            Source {
                data: Arc::new(transfer),
                drag: false,
                action: None,
            },
        );
        device.set_selection(Some(&source), serial);
        if let Some(old) = self.transfers.clipboard.replace(source) {
            self.transfers.sources.remove(&old.id());
            old.destroy();
        }
    }

    /// A screenshot on the clipboard through sash_shell_v1.set_screenshot_selection
    /// (the shell only, version 17): no keyboard or serial needed.
    pub(super) fn set_screenshot_clipboard(
        &mut self,
        shell: &crate::protocols::shell::sash_shell_v1::SashShellV1,
        transfer: Transfer,
    ) {
        let Some(manager) = self.transfers.manager.clone() else {
            return;
        };
        let source = manager.create_data_source(&self.qh, ());
        for (mime, _) in transfer.data.iter().take(MAX_MIMES) {
            source.offer(mime.clone());
        }
        self.transfers.sources.insert(
            source.id(),
            Source {
                data: Arc::new(transfer),
                drag: false,
                action: None,
            },
        );
        shell.set_screenshot_selection(&source);
        if let Some(old) = self.transfers.clipboard.replace(source) {
            self.transfers.sources.remove(&old.id());
            old.destroy();
        }
    }

    /// Takes the app's own data off the clipboard (only if it is still there:
    /// destroying the source ends the selection for every client).
    pub(super) fn clear_clipboard(&mut self) {
        if let Some(source) = self.transfers.clipboard.take() {
            self.transfers.sources.remove(&source.id());
            source.destroy();
        }
    }

    pub(super) fn paste(&mut self, tag: u64, wanted: Vec<String>) {
        let found = self
            .transfers
            .selection
            .clone()
            .and_then(|o| self.transfers.pick(&o, &wanted).map(|m| (o, m)));
        match found {
            Some((offer, mime)) => {
                self.transfers
                    .receive(&self.conn, &offer, mime, move |data| Arrived::Pasted {
                        tag,
                        data,
                    });
            }
            None => self.tell(Event::Pasted { tag, data: None }),
        }
    }

    pub(super) fn start_drag(
        &mut self,
        surface: SurfaceId,
        transfer: Transfer,
        actions: (bool, bool),
        icon: Option<DragIcon>,
    ) {
        // A drag refused by the compositor tells nothing back: its picture goes here.
        self.transfers.drop_icon();
        let (Some(manager), Some(device), Some(serial)) = (
            self.transfers.manager.clone(),
            self.transfers.device.clone(),
            self.press_serial,
        ) else {
            self.tell(Event::DragEnded {
                dropped: false,
                action: None,
            });
            return;
        };
        let Some(origin) = self
            .surfaces
            .get(&surface)
            .map(|s| s.layer.wl_surface().clone())
        else {
            return;
        };
        let source = manager.create_data_source(&self.qh, ());
        for (mime, _) in transfer.data.iter().take(MAX_MIMES) {
            source.offer(mime.clone());
        }
        let mut bits = DndAction::empty();
        if actions.0 {
            bits |= DndAction::Copy;
        }
        if actions.1 {
            bits |= DndAction::Move;
        }
        source.set_actions(bits);
        self.transfers.sources.insert(
            source.id(),
            Source {
                data: Arc::new(transfer),
                drag: true,
                action: None,
            },
        );
        let picture = icon.and_then(|icon| {
            let (buffer, _) = self
                .pool
                .create_buffer(
                    icon.width as i32,
                    icon.height as i32,
                    icon.width as i32 * 4,
                    wl_shm::Format::Abgr8888,
                )
                .ok()?;
            let pixels = buffer.canvas(&mut self.pool)?;
            let len = icon.pixels.len().min(pixels.len());
            pixels[..len].copy_from_slice(&icon.pixels[..len]);
            Some((self.compositor.create_surface(&self.qh), buffer, icon))
        });
        device.start_drag(
            Some(&source),
            &origin,
            picture.as_ref().map(|(surface, _, _)| surface),
            serial,
        );
        // The picture after start_drag (it has its role now); the hotspot is set once:
        // the compositor adds every offset to the last.
        if let Some((surface, buffer, icon)) = picture {
            let (hx, hy) = icon.hotspot;
            // A whole scale as the buffer scale; a fractional one through a viewport
            // at the picture's logical size (else drawn as it is, larger).
            let mut viewport = None;
            if icon.scale.fract() == 0.0 {
                if icon.scale > 1.0 {
                    surface.set_buffer_scale(icon.scale as i32);
                }
            } else if let Some(g) = &self.scaling {
                let v = g.viewport(&surface, &self.qh);
                v.set_destination(icon.size.0.max(1), icon.size.1.max(1));
                viewport = Some(v);
            }
            if buffer.attach_to(&surface).is_ok() {
                if surface.version() >= 5 {
                    surface.offset(-hx, -hy);
                } else {
                    // Version 4 and older: the offset goes with the (last) attach.
                    surface.attach(Some(buffer.wl_buffer()), -hx, -hy);
                }
                surface.damage_buffer(0, 0, icon.width as i32, icon.height as i32);
                surface.commit();
            }
            self.transfers.icon = Some((surface, buffer, viewport));
        }
        let _ = self.conn.flush();
    }

    /// The app's drag ended: its picture goes.
    pub(super) fn drag_done(&mut self) {
        self.transfers.drop_icon();
    }

    pub(super) fn accept_drops(&mut self, mimes: Vec<String>) {
        self.transfers.accept = mimes;
    }

    /// The app's answer for the drag over it: an action, or None to refuse here.
    pub(super) fn drop_action(&mut self, action: Option<DropAction>) {
        let accept = self.transfers.accept.clone();
        let Some(over) = &mut self.transfers.over else {
            return;
        };
        let mime = match action {
            Some(_) => {
                let have = self
                    .transfers
                    .offers
                    .get(&over.offer.id())
                    .cloned()
                    .unwrap_or_default();
                accept.iter().find(|w| have.contains(w)).cloned()
            }
            None => None,
        };
        over.offer.accept(over.serial, mime.clone());
        over.mime = mime.clone();
        match (action, mime) {
            (Some(a), Some(_)) => over
                .offer
                .set_actions(DndAction::Copy | DndAction::Move, a.bits()),
            _ => over
                .offer
                .set_actions(DndAction::empty(), DndAction::empty()),
        }
    }

    pub(super) fn arrived(&mut self, arrived: Arrived) {
        match arrived {
            Arrived::Pasted { tag, data } => self.tell(Event::Pasted { tag, data }),
            Arrived::Dropped {
                offer,
                surface,
                at,
                action,
                data,
            } => {
                if let Some(o) = self.transfers.dropping.remove(&offer) {
                    o.finish();
                    self.transfers.offers.remove(&o.id());
                    o.destroy();
                }
                self.tell(Event::Dropped {
                    surface,
                    x: at.0,
                    y: at.1,
                    action,
                    data,
                });
            }
        }
    }
}

impl<A: App> Dispatch<WlDataDeviceManager, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &WlDataDeviceManager,
        _: wl_data_device_manager::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl<A: App> Dispatch<WlDataDevice, ()> for Inner<A> {
    fn event(
        inner: &mut Self,
        _: &WlDataDevice,
        event: wl_data_device::Event,
        _: &(),
        conn: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_device::Event::DataOffer { id } => {
                inner.transfers.offers.insert(id.id(), Vec::new());
            }
            wl_data_device::Event::Selection { id } => {
                if let Some(old) = inner.transfers.selection.take()
                    && Some(&old) != id.as_ref()
                {
                    inner.transfers.forget(&old);
                }
                inner.transfers.selection = id;
            }
            wl_data_device::Event::Enter {
                serial,
                surface,
                x,
                y,
                id,
            } => {
                let Some(offer) = id else {
                    return;
                };
                let Some(target) = inner.id_of(&surface) else {
                    inner.transfers.forget(&offer);
                    return;
                };
                if let Some(old) = inner.transfers.over.take() {
                    inner.transfers.forget(&old.offer);
                }
                // Refused until the app answers (Ctl::drop_action).
                offer.accept(serial, None);
                offer.set_actions(DndAction::empty(), DndAction::empty());
                inner.transfers.over = Some(Over {
                    offer,
                    surface: target,
                    serial,
                    at: (x, y),
                    mime: None,
                    action: None,
                });
                inner.tell(Event::DragOver {
                    surface: target,
                    x,
                    y,
                });
            }
            wl_data_device::Event::Motion { x, y, .. } => {
                if let Some(over) = &mut inner.transfers.over {
                    over.at = (x, y);
                    let surface = over.surface;
                    inner.tell(Event::DragOver { surface, x, y });
                }
            }
            wl_data_device::Event::Leave => {
                if let Some(over) = inner.transfers.over.take() {
                    inner.transfers.forget(&over.offer);
                    inner.tell(Event::DragLeft {
                        surface: over.surface,
                    });
                }
            }
            wl_data_device::Event::Drop => {
                let Some(over) = inner.transfers.over.take() else {
                    return;
                };
                match (over.mime.clone(), over.action) {
                    (Some(mime), Some(action)) => {
                        let id = over.offer.id();
                        let (surface, at) = (over.surface, over.at);
                        inner
                            .transfers
                            .receive(conn, &over.offer, mime, move |data| Arrived::Dropped {
                                offer: id,
                                surface,
                                at,
                                action,
                                data,
                            });
                        inner.transfers.dropping.insert(over.offer.id(), over.offer);
                    }
                    _ => {
                        inner.transfers.forget(&over.offer);
                        inner.tell(Event::DragLeft {
                            surface: over.surface,
                        });
                    }
                }
            }
            _ => {}
        }
    }

    event_created_child!(Inner<A>, WlDataDevice, [
        wl_data_device::EVT_DATA_OFFER_OPCODE => (WlDataOffer, ()),
    ]);
}

impl<A: App> Dispatch<WlDataOffer, ()> for Inner<A> {
    fn event(
        inner: &mut Self,
        offer: &WlDataOffer,
        event: wl_data_offer::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_offer::Event::Offer { mime_type } => {
                if let Some(list) = inner.transfers.offers.get_mut(&offer.id())
                    && list.len() < MAX_MIMES
                    && mime_type.len() <= MAX_MIME
                {
                    list.push(mime_type);
                }
            }
            wl_data_offer::Event::Action {
                dnd_action: WEnum::Value(a),
            } => {
                if let Some(over) = &mut inner.transfers.over
                    && &over.offer == offer
                {
                    over.action = DropAction::of(a);
                }
            }
            _ => {}
        }
    }
}

impl<A: App> Dispatch<WlDataSource, ()> for Inner<A> {
    fn event(
        inner: &mut Self,
        source: &WlDataSource,
        event: wl_data_source::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        match event {
            wl_data_source::Event::Send { mime_type, fd } => {
                let bytes = inner.transfers.sources.get(&source.id()).and_then(|s| {
                    s.data
                        .data
                        .iter()
                        .find(|(m, _)| *m == mime_type)
                        .map(|(_, b)| b.clone())
                });
                match bytes {
                    Some(b) => inner.transfers.send(fd, b),
                    None => drop(fd),
                }
            }
            wl_data_source::Event::Action {
                dnd_action: WEnum::Value(a),
            } => {
                if let Some(s) = inner.transfers.sources.get_mut(&source.id()) {
                    s.action = DropAction::of(a);
                }
            }
            wl_data_source::Event::Cancelled => {
                let was = inner.transfers.sources.remove(&source.id());
                if inner.transfers.clipboard.as_ref() == Some(source) {
                    inner.transfers.clipboard = None;
                }
                source.destroy();
                if was.is_some_and(|s| s.drag) {
                    inner.drag_done();
                    inner.tell(Event::DragEnded {
                        dropped: false,
                        action: None,
                    });
                }
            }
            wl_data_source::Event::DndFinished => {
                let action = inner
                    .transfers
                    .sources
                    .remove(&source.id())
                    .and_then(|s| s.action);
                source.destroy();
                inner.drag_done();
                inner.tell(Event::DragEnded {
                    dropped: true,
                    action,
                });
            }
            _ => {}
        }
    }
}
