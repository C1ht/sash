// SPDX-License-Identifier: Apache-2.0

//! The clipboard keeper (owner, 2026-12-20; docs/clipboard-investigation.md, option a
//! with the recommended answers): what was copied stays pasteable after the copying app
//! closes.
//!
//! - When a selection is set (Wayland or X11), sash-wm reads one type of it at once:
//!   the first text type of TEXT_TYPES the source offers, else (only with no text) the
//!   first image type of IMAGE_TYPES. A source offering PASSWORD_HINT is never read
//!   (only the type's presence is looked at); every other type (rich text, file lists,
//!   text/uri-list, x-special/gnome-copied-files) is never kept.
//! - The read never blocks the main loop: a non-blocking pipe driven by calloop, at
//!   most STEP_BYTES per wake-up, the cap of the type, READ_DEADLINE. One read at a
//!   time: a new selection (or a clear) cancels the read in progress. At most
//!   MAX_READS per client per RECEIVE_WINDOW start. A read over the cap, past the
//!   deadline, failing, or whose source went away first keeps nothing.
//! - A complete copy waits as the standby of the live selection. When that selection's
//!   source goes away (destroyed, its client gone, the X11 owner gone) the standby
//!   becomes the selection in the same step (data_device/mod.rs, `source_gone`), so a
//!   paste right after the app closed works. It is offered under the M10 focus rules
//!   and limits, like any selection.
//! - Serving the kept copy is non-blocking too: the reader's fd is made non-blocking,
//!   written STEP_BYTES per wake-up, closed at the end or at SERVE_DEADLINE; at most
//!   MAX_SERVES at once (beyond, the fd is closed at once: the reader sees end of file).
//! - The bytes live only in memory (SecretBuf): an anonymous mapping marked
//!   MADV_DONTDUMP (no copy in a core dump), never on disk, never logged or recorded,
//!   zeroed when dropped. A replaced or cleared copy is dropped at once; a serve still
//!   writing it holds it until it ends (at most SERVE_DEADLINE).
//! - Recorded: `selection_kept` and `selection_not_kept` with one reason word; never
//!   MIME names, sizes or bytes.

use std::{
    collections::HashMap,
    fs::File,
    io::{self, Read, Write},
    os::fd::{AsFd, OwnedFd},
    ptr::NonNull,
    rc::Rc,
    sync::atomic::{Ordering, compiler_fence},
    time::Duration,
};

use nix::{
    fcntl::{FcntlArg, OFlag, fcntl},
    libc,
};
use smithay::reexports::{
    calloop::{
        Interest, Mode, PostAction, RegistrationToken,
        generic::Generic,
        timer::{TimeoutAction, Timer},
    },
    wayland_server::backend::{ClientId, ObjectId},
};

use super::limits::ReceiveRate;
use crate::state::Sash;

/// Text types kept, in order of preference (mutter's list plus the X11 name).
pub const TEXT_TYPES: [&str; 3] = ["text/plain;charset=utf-8", "text/plain", "UTF8_STRING"];
/// Image types kept, in order, only when no text type is offered (no TIFF, no SVG).
pub const IMAGE_TYPES: [&str; 5] = [
    "image/png",
    "image/jpeg",
    "image/webp",
    "image/gif",
    "image/bmp",
];
/// Password managers mark copied secrets with this type: such a copy is never kept.
pub const PASSWORD_HINT: &str = "x-kde-passwordManagerHint";
/// The largest text copy kept.
pub const TEXT_CAP: usize = 4 * 1024 * 1024;
/// The largest image copy kept.
pub const IMAGE_CAP: usize = 32 * 1024 * 1024;
/// A copy not read to its end by then is not kept.
pub const READ_DEADLINE: Duration = Duration::from_secs(5);
/// A reader not served to the end by then gets its fd closed.
pub const SERVE_DEADLINE: Duration = Duration::from_secs(5);
/// Bytes read or written per wake-up.
pub const STEP_BYTES: usize = 64 * 1024;
/// Serves of the kept copy at once.
pub const MAX_SERVES: usize = 4;

/// Why a copy was not kept: one word, the only thing recorded or logged.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NotKept {
    /// The source offers PASSWORD_HINT.
    Hint,
    /// No text or image type to keep.
    Type,
    /// Over the cap of its type.
    Size,
    /// Not complete by READ_DEADLINE.
    Timeout,
    /// The source went away before its end of file.
    Gone,
    /// The copy rate of its client (MAX_READS a second).
    Rate,
    /// A new selection or a clear came first.
    Replaced,
    /// A pipe, a mapping or the event loop failed.
    Error,
}

impl NotKept {
    pub fn word(self) -> &'static str {
        match self {
            Self::Hint => "hint",
            Self::Type => "type",
            Self::Size => "size",
            Self::Timeout => "timeout",
            Self::Gone => "gone",
            Self::Rate => "rate",
            Self::Replaced => "replaced",
            Self::Error => "error",
        }
    }
}

/// What to keep of a selection offering `offered`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Choice {
    Keep {
        /// The type read.
        mime: String,
        /// The names it is offered under once kept: the text names the source offered
        /// (the same bytes), or the one image type.
        names: Vec<String>,
        cap: usize,
    },
    Skip(NotKept),
}

/// Chooses the one type kept of a selection (pure; looks only at the names).
pub fn choose(offered: &[String]) -> Choice {
    let has = |name: &str| offered.iter().any(|n| n == name);
    if has(PASSWORD_HINT) {
        return Choice::Skip(NotKept::Hint);
    }
    if let Some(mime) = TEXT_TYPES.iter().find(|t| has(t)) {
        return Choice::Keep {
            mime: mime.to_string(),
            names: TEXT_TYPES
                .iter()
                .filter(|t| has(t))
                .map(|t| t.to_string())
                .collect(),
            cap: TEXT_CAP,
        };
    }
    if let Some(mime) = IMAGE_TYPES.iter().find(|t| has(t)) {
        return Choice::Keep {
            mime: mime.to_string(),
            names: vec![mime.to_string()],
            cap: IMAGE_CAP,
        };
    }
    Choice::Skip(NotKept::Type)
}

fn page_size() -> usize {
    // SAFETY: sysconf has no preconditions.
    let page = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
    usize::try_from(page)
        .ok()
        .filter(|p| *p > 0)
        .unwrap_or(4096)
}

fn round_up(n: usize, page: usize) -> usize {
    n.div_ceil(page) * page
}

/// Bytes of a copy: an anonymous private mapping of the cap plus one byte (address
/// space only; pages come as they are written), marked MADV_DONTDUMP so no core dump
/// carries it. Zeroed when wiped or dropped (`fill(0)` and a compiler fence, before the
/// pointer goes to munmap). Never copied elsewhere: reads go straight into it.
pub struct SecretBuf {
    ptr: NonNull<u8>,
    mapped: usize,
    len: usize,
}

impl SecretBuf {
    /// Room for `cap` bytes and one more (so a read past the cap is seen).
    pub fn with_cap(cap: usize) -> io::Result<Self> {
        let page = page_size();
        let mapped = round_up(cap.saturating_add(1), page).max(page);
        // SAFETY: a new anonymous mapping; no existing memory is touched.
        let ptr = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                mapped,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS | libc::MAP_NORESERVE,
                -1,
                0,
            )
        };
        if ptr == libc::MAP_FAILED {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `ptr` and `mapped` are exactly the mapping made above.
        if unsafe { libc::madvise(ptr, mapped, libc::MADV_DONTDUMP) } != 0 {
            let err = io::Error::last_os_error();
            // SAFETY: as above; nothing refers to the mapping yet.
            unsafe { libc::munmap(ptr, mapped) };
            return Err(err);
        }
        let ptr = NonNull::new(ptr.cast::<u8>()).ok_or_else(io::Error::last_os_error)?;
        Ok(Self {
            ptr,
            mapped,
            len: 0,
        })
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn as_slice(&self) -> &[u8] {
        // SAFETY: the first `len` bytes are mapped and initialised (anonymous mappings
        // start zeroed).
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.len) }
    }

    /// Up to `max` bytes of the room after the data.
    pub fn spare_mut(&mut self, max: usize) -> &mut [u8] {
        let n = (self.mapped - self.len).min(max);
        // SAFETY: [len, len + n) lies inside the mapping, is initialised (zeroed or
        // wiped) and is borrowed mutably through `self` only.
        unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr().add(self.len), n) }
    }

    /// `n` bytes of the spare room were filled.
    pub fn advance(&mut self, n: usize) {
        self.len = (self.len + n).min(self.mapped);
    }

    /// Gives the address space past the data back (a complete copy no longer grows).
    pub fn trim(&mut self) {
        let page = page_size();
        let keep = round_up(self.len, page).max(page);
        if keep < self.mapped {
            // SAFETY: [keep, mapped) is the tail of our own mapping, page aligned, and
            // no slice refers to it (nothing past `len` is borrowed now).
            let tail = unsafe { self.ptr.as_ptr().add(keep) };
            if unsafe { libc::munmap(tail.cast(), self.mapped - keep) } == 0 {
                self.mapped = keep;
            }
        }
    }

    /// Zeroes the data and empties the buffer.
    pub fn wipe(&mut self) {
        // SAFETY: the first `len` bytes are ours, mapped and initialised.
        let data = unsafe { std::slice::from_raw_parts_mut(self.ptr.as_ptr(), self.len) };
        data.fill(0);
        compiler_fence(Ordering::SeqCst);
        self.len = 0;
    }

    /// The whole mapping, data or not (tests: proves the wipe).
    #[cfg(test)]
    pub fn mapping(&self) -> &[u8] {
        // SAFETY: the whole mapping is initialised memory of ours.
        unsafe { std::slice::from_raw_parts(self.ptr.as_ptr(), self.mapped) }
    }
}

impl Drop for SecretBuf {
    fn drop(&mut self) {
        self.wipe();
        // SAFETY: our own mapping, unmapped once; the pointer is not used after.
        unsafe { libc::munmap(self.ptr.as_ptr().cast(), self.mapped) };
    }
}

/// A complete copy.
pub struct Kept {
    pub(crate) buf: SecretBuf,
    /// The names it is offered under.
    pub(crate) names: Vec<String>,
}

impl Kept {
    pub fn names(&self) -> &[String] {
        &self.names
    }
}

/// Whose selection a read or a standby copy belongs to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Origin {
    Wayland(ObjectId),
    /// The X11 selection with this number.
    X11(u64),
}

/// Who a copy-time read is counted against.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum RateKey {
    Client(ClientId),
    /// Every X11 app (they share Xwayland's connection).
    X11,
}

struct Reading {
    id: u64,
    origin: Origin,
    names: Vec<String>,
    cap: usize,
    buf: SecretBuf,
    fd: RegistrationToken,
    timer: RegistrationToken,
}

struct Serving {
    id: u64,
    kept: Rc<Kept>,
    pos: usize,
    fd: RegistrationToken,
    timer: RegistrationToken,
}

/// The keeper's state (in DataDevices).
pub struct Keeper {
    reading: Option<Reading>,
    /// The complete copy of the live selection, waiting for its source to go away.
    standby: Option<(Origin, Rc<Kept>)>,
    serves: Vec<Serving>,
    rates: HashMap<RateKey, ReceiveRate>,
    next_id: u64,
    /// READ_DEADLINE and SERVE_DEADLINE (tests shorten them).
    pub read_deadline: Duration,
    pub serve_deadline: Duration,
    /// Counts (tests and debug logs).
    pub reads_started: u64,
    pub reads_refused: u64,
    pub serves_refused: u64,
}

impl Default for Keeper {
    fn default() -> Self {
        Self {
            reading: None,
            standby: None,
            serves: Vec::new(),
            rates: HashMap::new(),
            next_id: 0,
            read_deadline: READ_DEADLINE,
            serve_deadline: SERVE_DEADLINE,
            reads_started: 0,
            reads_refused: 0,
            serves_refused: 0,
        }
    }
}

impl Keeper {
    /// Whether a read is in progress (tests).
    #[cfg(test)]
    pub fn reading(&self) -> bool {
        self.reading.is_some()
    }

    /// The standby copy (tests).
    #[cfg(test)]
    pub fn standby(&self) -> Option<&Rc<Kept>> {
        self.standby.as_ref().map(|(_, k)| k)
    }

    /// Serves in progress (tests).
    #[cfg(test)]
    pub fn serves(&self) -> usize {
        self.serves.len()
    }
}

/// Adds O_NONBLOCK to `fd`'s flags.
fn set_nonblocking(fd: impl AsFd) -> io::Result<()> {
    let flags = fcntl(fd.as_fd(), FcntlArg::F_GETFL).map_err(io::Error::from)?;
    let flags = OFlag::from_bits_retain(flags) | OFlag::O_NONBLOCK;
    fcntl(fd.as_fd(), FcntlArg::F_SETFL(flags)).map_err(io::Error::from)?;
    Ok(())
}

impl Sash {
    fn not_kept(&mut self, reason: NotKept) {
        tracing::debug!(reason = reason.word(), "clipboard copy not kept");
        record!(self, "selection_not_kept", "reason" => reason.word());
    }

    /// Ends the read in progress (returning it), removing its fd and timer sources
    /// unless the caller is that source's own callback.
    fn end_reading(&mut self, remove_fd: bool, remove_timer: bool) -> Option<Reading> {
        let reading = self.clipboard.keeper.reading.take()?;
        if remove_fd {
            self.loop_handle.remove(reading.fd);
        }
        if remove_timer {
            self.loop_handle.remove(reading.timer);
        }
        Some(reading)
    }

    /// The live selection ends or is replaced: the read in progress is cancelled
    /// (its bytes zeroed) and the standby copy dropped.
    pub(super) fn keeper_drop_live(&mut self, reason: NotKept) {
        if self.end_reading(true, true).is_some() {
            self.not_kept(reason);
        }
        self.clipboard.keeper.standby = None;
    }

    /// A new selection from `origin` offering `offered`: starts reading the type kept.
    /// Returns that type and the pipe's write end, for the caller to hand to the source
    /// (wl_data_source.send, or the X11 bridge); None if nothing is read.
    pub(super) fn keeper_begin(
        &mut self,
        origin: Origin,
        offered: &[String],
        rate: RateKey,
    ) -> Option<(String, OwnedFd)> {
        self.keeper_drop_live(NotKept::Replaced);
        let (mime, names, cap) = match choose(offered) {
            Choice::Keep { mime, names, cap } => (mime, names, cap),
            Choice::Skip(reason) => {
                self.not_kept(reason);
                return None;
            }
        };
        let now = self.clipboard.now();
        let keeper = &mut self.clipboard.keeper;
        keeper.rates.retain(|_, r| !r.is_idle(now));
        if !keeper.rates.entry(rate).or_default().allow(now) {
            keeper.reads_refused += 1;
            self.not_kept(NotKept::Rate);
            return None;
        }
        let started = SecretBuf::with_cap(cap).and_then(|buf| {
            let (reader, writer) = std::io::pipe()?;
            set_nonblocking(&reader)?;
            Ok((
                buf,
                File::from(OwnedFd::from(reader)),
                OwnedFd::from(writer),
            ))
        });
        let Ok((buf, reader, writer)) = started else {
            self.not_kept(NotKept::Error);
            return None;
        };
        let keeper = &mut self.clipboard.keeper;
        keeper.next_id += 1;
        let id = keeper.next_id;
        let deadline = keeper.read_deadline;
        let fd = self.loop_handle.insert_source(
            Generic::new(reader, Interest::READ, Mode::Level),
            move |_, file, server| Ok(server.state.keeper_readable(id, file)),
        );
        let Ok(fd) = fd else {
            self.not_kept(NotKept::Error);
            return None;
        };
        let timer =
            self.loop_handle
                .insert_source(Timer::from_duration(deadline), move |_, _, server| {
                    server.state.keeper_read_timeout(id);
                    TimeoutAction::Drop
                });
        let Ok(timer) = timer else {
            self.loop_handle.remove(fd);
            self.not_kept(NotKept::Error);
            return None;
        };
        let keeper = &mut self.clipboard.keeper;
        keeper.reads_started += 1;
        keeper.reading = Some(Reading {
            id,
            origin,
            names,
            cap,
            buf,
            fd,
            timer,
        });
        Some((mime, writer))
    }

    /// Handing the write end to the source failed: the read is dropped.
    pub(crate) fn keeper_abort(&mut self) {
        if self.end_reading(true, true).is_some() {
            self.not_kept(NotKept::Error);
        }
    }

    /// The read's pipe is readable: at most STEP_BYTES are taken.
    fn keeper_readable(&mut self, id: u64, file: &File) -> PostAction {
        let Some(reading) = self
            .clipboard
            .keeper
            .reading
            .as_mut()
            .filter(|r| r.id == id)
        else {
            return PostAction::Remove;
        };
        let mut file = file;
        match file.read(reading.buf.spare_mut(STEP_BYTES)) {
            Ok(0) => {
                // End of file while the source is alive (its going away cancels the
                // read first): the copy is complete.
                let Some(mut reading) = self.end_reading(false, true) else {
                    return PostAction::Remove;
                };
                reading.buf.trim();
                let kept = Kept {
                    buf: reading.buf,
                    names: reading.names,
                };
                self.clipboard.keeper.standby = Some((reading.origin, Rc::new(kept)));
                tracing::debug!("clipboard copy kept");
                record!(self, "selection_kept", "reason" => "complete");
                PostAction::Remove
            }
            Ok(n) => {
                reading.buf.advance(n);
                if reading.buf.len() > reading.cap {
                    self.end_reading(false, true);
                    self.not_kept(NotKept::Size);
                    return PostAction::Remove;
                }
                PostAction::Continue
            }
            Err(err)
                if matches!(
                    err.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                PostAction::Continue
            }
            Err(_) => {
                self.end_reading(false, true);
                self.not_kept(NotKept::Error);
                PostAction::Remove
            }
        }
    }

    fn keeper_read_timeout(&mut self, id: u64) {
        if self
            .clipboard
            .keeper
            .reading
            .as_ref()
            .is_some_and(|r| r.id == id)
        {
            self.end_reading(true, false);
            self.not_kept(NotKept::Timeout);
        }
    }

    /// The source of `origin` went away: a read of it is dropped (partial copies are
    /// never kept); its complete copy, if any, is returned to become the selection.
    pub(super) fn keeper_take_over(&mut self, origin: &Origin) -> Option<Rc<Kept>> {
        if self
            .clipboard
            .keeper
            .reading
            .as_ref()
            .is_some_and(|r| r.origin == *origin)
        {
            self.end_reading(true, true);
            self.not_kept(NotKept::Gone);
            return None;
        }
        let keeper = &mut self.clipboard.keeper;
        if keeper.standby.as_ref().is_some_and(|(o, _)| o == origin) {
            let (_, kept) = keeper.standby.take()?;
            tracing::debug!("the kept clipboard copy is the selection");
            record!(self, "selection_kept", "reason" => "takeover");
            return Some(kept);
        }
        None
    }

    /// Writes `kept` into a reader's `fd` (the focus rule and the receive rate were
    /// checked by the caller), without blocking; beyond MAX_SERVES the fd is closed.
    pub(crate) fn keeper_serve(&mut self, kept: Rc<Kept>, fd: OwnedFd) {
        let keeper = &mut self.clipboard.keeper;
        if keeper.serves.len() >= MAX_SERVES {
            keeper.serves_refused += 1;
            tracing::debug!(
                refused = keeper.serves_refused,
                "paste of the kept copy refused: serves at once"
            );
            return;
        }
        if set_nonblocking(&fd).is_err() {
            tracing::debug!("paste of the kept copy refused: not a pipe");
            return;
        }
        keeper.next_id += 1;
        let id = keeper.next_id;
        let deadline = keeper.serve_deadline;
        let token = self.loop_handle.insert_source(
            Generic::new(File::from(fd), Interest::WRITE, Mode::Level),
            move |_, file, server| Ok(server.state.keeper_writable(id, file)),
        );
        let Ok(token) = token else {
            tracing::debug!("paste of the kept copy refused: fd not pollable");
            return;
        };
        let timer =
            self.loop_handle
                .insert_source(Timer::from_duration(deadline), move |_, _, server| {
                    server.state.keeper_serve_timeout(id);
                    TimeoutAction::Drop
                });
        let Ok(timer) = timer else {
            self.loop_handle.remove(token);
            return;
        };
        self.clipboard.keeper.serves.push(Serving {
            id,
            kept,
            pos: 0,
            fd: token,
            timer,
        });
    }

    /// A reader's fd is writable: at most STEP_BYTES are written.
    fn keeper_writable(&mut self, id: u64, file: &File) -> PostAction {
        let serves = &mut self.clipboard.keeper.serves;
        let Some(i) = serves.iter().position(|s| s.id == id) else {
            return PostAction::Remove;
        };
        let serve = &mut serves[i];
        let rest = &serve.kept.buf.as_slice()[serve.pos..];
        let step = &rest[..rest.len().min(STEP_BYTES)];
        let mut file = file;
        let done = if step.is_empty() {
            true
        } else {
            match file.write(step) {
                Ok(n) => {
                    serve.pos += n;
                    serve.pos >= serve.kept.buf.len()
                }
                Err(err)
                    if matches!(
                        err.kind(),
                        io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                    ) =>
                {
                    false
                }
                // The reader went away (EPIPE) or another error: stop.
                Err(_) => true,
            }
        };
        if !done {
            return PostAction::Continue;
        }
        let serve = serves.swap_remove(i);
        self.loop_handle.remove(serve.timer);
        // The fd closes when the source is removed: the reader sees end of file.
        PostAction::Remove
    }

    fn keeper_serve_timeout(&mut self, id: u64) {
        let serves = &mut self.clipboard.keeper.serves;
        if let Some(i) = serves.iter().position(|s| s.id == id) {
            let serve = serves.swap_remove(i);
            self.loop_handle.remove(serve.fd);
            tracing::debug!("paste of the kept copy cut at its deadline");
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn text_first_then_one_image_and_never_hinted_copies() {
        assert_eq!(
            choose(&names(&[
                "text/html",
                "text/plain",
                "text/plain;charset=utf-8"
            ])),
            Choice::Keep {
                mime: "text/plain;charset=utf-8".into(),
                names: names(&["text/plain;charset=utf-8", "text/plain"]),
                cap: TEXT_CAP,
            }
        );
        assert_eq!(
            choose(&names(&["image/png", "UTF8_STRING"])),
            Choice::Keep {
                mime: "UTF8_STRING".into(),
                names: names(&["UTF8_STRING"]),
                cap: TEXT_CAP,
            },
            "text wins over an image"
        );
        assert_eq!(
            choose(&names(&["image/tiff", "image/jpeg", "image/png"])),
            Choice::Keep {
                mime: "image/png".into(),
                names: names(&["image/png"]),
                cap: IMAGE_CAP,
            }
        );
        assert_eq!(
            choose(&names(&["text/plain", PASSWORD_HINT])),
            Choice::Skip(NotKept::Hint)
        );
        for only in [
            "text/uri-list",
            "x-special/gnome-copied-files",
            "text/html",
            "image/svg+xml",
            "image/tiff",
            "application/octet-stream",
        ] {
            assert_eq!(
                choose(&names(&[only])),
                Choice::Skip(NotKept::Type),
                "{only}"
            );
        }
        // A Files copy: the file lists are not kept, its text is.
        assert_eq!(
            choose(&names(&[
                "x-special/gnome-copied-files",
                "text/uri-list",
                "text/plain"
            ])),
            Choice::Keep {
                mime: "text/plain".into(),
                names: names(&["text/plain"]),
                cap: TEXT_CAP,
            }
        );
    }

    /// The owner's zeroing rule, on the buffer type: a wiped (replaced, cleared) copy
    /// leaves only zeros in its whole mapping.
    #[test]
    fn a_wiped_copy_is_zeroed() {
        let mut buf = SecretBuf::with_cap(100_000).unwrap();
        let mut written = 0;
        while written < 70_000 {
            let room = buf.spare_mut(STEP_BYTES);
            let n = room.len().min(70_000 - written);
            room[..n].fill(0xA5);
            buf.advance(n);
            written += n;
        }
        assert_eq!(buf.len(), 70_000);
        assert!(buf.as_slice().iter().all(|b| *b == 0xA5));
        buf.trim();
        assert!(buf.mapping().len() >= 70_000);
        buf.wipe();
        assert_eq!(buf.len(), 0);
        assert!(buf.mapping().iter().all(|b| *b == 0), "zeroed");
    }

    /// One byte past the cap fits, so an over-cap source is seen.
    #[test]
    fn the_buffer_holds_one_byte_past_its_cap() {
        let mut buf = SecretBuf::with_cap(10).unwrap();
        let mut total = 0;
        loop {
            let room = buf.spare_mut(3);
            if room.is_empty() {
                break;
            }
            let n = room.len();
            buf.advance(n);
            total += n;
            if total > 10 {
                break;
            }
        }
        assert!(buf.len() > 10);
    }

    proptest! {
        /// Whatever is offered: a hinted copy is never kept, the type kept is one the
        /// source offers, text wins over images, and the names offered back are the
        /// source's own.
        #[test]
        fn the_choice_is_always_offered_and_never_hinted(
            picks in proptest::collection::vec(0usize..14, 0..10)
        ) {
            const POOL: [&str; 14] = [
                "text/plain;charset=utf-8", "text/plain", "UTF8_STRING", "image/png",
                "image/jpeg", "image/webp", "image/gif", "image/bmp", "image/tiff",
                "image/svg+xml", "text/html", "text/uri-list",
                "x-special/gnome-copied-files", PASSWORD_HINT,
            ];
            let offered: Vec<String> = picks.iter().map(|i| POOL[*i].to_string()).collect();
            let hinted = offered.iter().any(|n| n == PASSWORD_HINT);
            let text = offered.iter().any(|n| TEXT_TYPES.contains(&n.as_str()));
            match choose(&offered) {
                Choice::Keep { mime, names, cap } => {
                    prop_assert!(!hinted);
                    prop_assert!(offered.contains(&mime));
                    prop_assert!(names.contains(&mime));
                    prop_assert!(names.iter().all(|n| offered.contains(n)));
                    if text {
                        prop_assert!(TEXT_TYPES.contains(&mime.as_str()));
                        prop_assert_eq!(cap, TEXT_CAP);
                    } else {
                        prop_assert!(IMAGE_TYPES.contains(&mime.as_str()));
                        prop_assert_eq!(names.len(), 1);
                        prop_assert_eq!(cap, IMAGE_CAP);
                    }
                }
                Choice::Skip(reason) => {
                    if hinted {
                        prop_assert_eq!(reason, NotKept::Hint);
                    } else {
                        prop_assert_eq!(reason, NotKept::Type);
                        prop_assert!(!text);
                        prop_assert!(!offered.iter().any(|n| IMAGE_TYPES.contains(&n.as_str())));
                    }
                }
            }
        }
    }
}
