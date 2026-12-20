// SPDX-License-Identifier: Apache-2.0

//! The built-in screenshot tool, sash-wm's side (owner, 2026-12-16; CLAUDE.md
//! "Screenshots, X11 apps and screen sharing"; docs/capture-x11-investigation.md,
//! part 2). In every build:
//!
//! - Print (the screenshot tool: the whole screen, frozen, for the shell's tool, with
//!   the windows drawn on it; owner, 2026-12-19, mockup 56), Shift+Print (the whole
//!   screen at once) and Alt+Print (the focused window alone, at once) are global keys;
//!   the shell asks the same with sash_shell_v1.take_screenshot (the Screenshot portal,
//!   after the user agreed; the tool's delayed captures) and a chosen window with
//!   take_window_screenshot (version 21).
//! - The request waits for the backend's next frame: the backend's renderer draws the
//!   session offscreen (render::shot_elements: never the cursor, never the lock surface,
//!   nothing while the session lock is active) and reads it back. Nothing is committed
//!   to the screen.
//! - The pixels go to the shell's privileged connection only, as a sealed memfd
//!   (sash_shell_v1.screenshot, version 17); sash-wm never writes a file and never logs
//!   or records anything of the picture. The shell saves it, copies it and tells the
//!   user.
//!
//! The debug-only capture (capture.rs, SIGUSR1) is separate and stays compiled out of
//! release builds.

use std::{
    error::Error,
    io::Write,
    os::fd::OwnedFd,
    time::{Duration, Instant},
};

use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            Bind, ExportMem, Offscreen,
            damage::OutputDamageTracker,
            gles::{GlesRenderer, GlesTexture},
        },
    },
    reexports::wayland_server::Resource,
    utils::{Buffer, Physical, Rectangle, Size, Transform},
};

use crate::{
    layout::{Rect, WindowId},
    render::{self, Shot},
    sash_protocols::shell::sash_shell_v1::ScreenshotKind,
    state::Sash,
};

/// The sash_shell_v1 version that has the screenshot events.
pub const SHELL_VERSION: u32 = 17;
/// The version with the tool's windows (screenshot_window, take_window_screenshot).
pub const WINDOWS_VERSION: u32 = 21;
/// screenshot_window events before one picture at most.
pub const MAX_WINDOWS: usize = 64;
/// Requests waiting for a frame at most; more are refused.
const MAX_PENDING: usize = 4;
/// A request whose frame has not come by then is dropped (a hidden nested window, a
/// paused session): a stale one never fires later.
const EXPIRES: Duration = Duration::from_secs(3);

/// What a screenshot shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Screen,
    Region,
    Window,
}

impl Kind {
    fn wire(self) -> ScreenshotKind {
        match self {
            Kind::Screen => ScreenshotKind::Screen,
            Kind::Region => ScreenshotKind::Region,
            Kind::Window => ScreenshotKind::Window,
        }
    }

    pub fn from_wire(kind: ScreenshotKind) -> Self {
        match kind {
            ScreenshotKind::Screen => Kind::Screen,
            ScreenshotKind::Region => Kind::Region,
            ScreenshotKind::Window => Kind::Window,
        }
    }
}

/// A screenshot asked for, waiting for the next frame.
#[derive(Clone, Copy, Debug)]
struct Wanted {
    /// 0 for a key, else the shell's take_screenshot id.
    id: u32,
    kind: Kind,
    /// The window of a window shot (the focused one when asked).
    window: Option<WindowId>,
    asked: Instant,
    /// The monitor it is of (multi-monitor M1.7): the primary for the old requests,
    /// the active monitor for Shift+Print, every monitor for Print, the window's for a
    /// window shot, the object's for sash_shell_output_v1.take_screenshot.
    monitor: crate::monitors::MonitorId,
    /// Asked through a sash_shell_output_v1: answered there only.
    via_output: bool,
}

#[derive(Default)]
pub struct Screenshots {
    pending: Vec<Wanted>,
    /// Screenshots handed to the shell (tests).
    pub delivered: u64,
}

impl Screenshots {
    pub fn is_pending(&self) -> bool {
        !self.pending.is_empty()
    }

    /// Tests: the waiting requests as (id, kind).
    #[cfg(test)]
    pub fn pending_for_tests(&self) -> Vec<(u32, Kind)> {
        self.pending.iter().map(|w| (w.id, w.kind)).collect()
    }

    /// Tests: the window a waiting request `id` takes.
    #[cfg(test)]
    pub fn pending_window_for_tests(&self, id: u32) -> Option<WindowId> {
        self.pending.iter().find(|w| w.id == id)?.window
    }

    /// Tests: the monitors the waiting requests are of, as (id, monitor id).
    #[cfg(test)]
    pub fn pending_monitors_for_tests(&self) -> Vec<(u32, u32)> {
        self.pending.iter().map(|w| (w.id, w.monitor.0)).collect()
    }

    #[cfg(test)]
    pub fn clear_for_tests(&mut self) {
        self.pending.clear();
    }
}

/// The pixels of a screenshot: RGBA, premultiplied, rows top to bottom, no padding.
pub struct Picture {
    pub width: i32,
    pub height: i32,
    pub pixels: Vec<u8>,
}

impl Sash {
    /// A screenshot key, or the shell's take_screenshot: asked for now, taken at the
    /// next frame. Refused (screenshot_failed for a shell request) while the session is
    /// locked, on the login screen, with no shell to take it, or with no focused window
    /// for a window shot.
    pub fn want_screenshot(&mut self, id: u32, kind: Kind) {
        let window = self.windows.focused();
        // Which monitors (M1.7): a key's region (Print's tool) freezes every monitor,
        // Shift+Print takes the active one, the old requests the primary, a window
        // shot the window's.
        let monitors: Vec<usize> = match kind {
            Kind::Window => vec![window.and_then(|w| self.windows.monitor_of(w)).unwrap_or(0)],
            Kind::Region if id == 0 => (0..self.windows.monitors().len()).collect(),
            Kind::Screen if id == 0 => vec![self.windows.active_monitor()],
            _ => vec![self.windows.primary_index()],
        };
        for m in monitors {
            self.want_screenshot_of(id, kind, window, m, false);
        }
    }

    /// sash_shell_output_v1.take_screenshot: of monitor `m`, answered on its objects.
    pub fn want_screenshot_on(&mut self, id: u32, kind: Kind, m: usize) {
        let window = self.windows.focused();
        self.want_screenshot_of(id, kind, window, m, true);
    }

    /// The shell's take_window_screenshot: the window `identifier` names, alone. Refused
    /// as `want_screenshot`, and for a window that is not drawn on the shown workspace.
    pub fn want_window_screenshot(&mut self, id: u32, identifier: &str) {
        if id == 0 {
            return;
        }
        let window = self
            .window_list
            .window(identifier)
            .filter(|w| self.visible_windows().iter().any(|v| v.id == *w));
        match window {
            Some(window) => {
                let m = self.windows.monitor_of(window).unwrap_or(0);
                self.want_screenshot_of(id, Kind::Window, Some(window), m, false);
            }
            None => {
                tracing::debug!("window screenshot refused: not a shown window");
                self.screenshot_failed(id);
            }
        }
    }

    fn want_screenshot_of(
        &mut self,
        id: u32,
        kind: Kind,
        window: Option<WindowId>,
        monitor: usize,
        via_output: bool,
    ) {
        let refused = if self.session_lock.active() {
            Some("the session is locked")
        } else if self.greeter_mode() {
            Some("the login screen")
        } else if self
            .window_list
            .shells_since(SHELL_VERSION)
            .next()
            .is_none()
        {
            Some("no shell takes screenshots")
        } else if kind == Kind::Window && window.is_none() {
            Some("no focused window")
        } else if self.screenshots.pending.len() >= MAX_PENDING {
            Some("too many waiting")
        } else {
            None
        };
        if let Some(why) = refused {
            tracing::debug!(?kind, why, "screenshot refused");
            self.screenshot_failed(id);
            return;
        }
        tracing::debug!(?kind, "screenshot asked for");
        record!(self, "screenshot_asked", "kind" => format!("{kind:?}"));
        self.screenshots.pending.push(Wanted {
            id,
            kind,
            window: window.filter(|_| kind == Kind::Window),
            asked: Instant::now(),
            monitor: self.windows.monitor(monitor).id,
            via_output,
        });
        self.request_redraw();
    }

    /// Tells the shell a request could not be served (nothing for a key: the user sees
    /// nothing happen, as with any key that does nothing).
    pub fn screenshot_failed(&self, id: u32) {
        if id == 0 {
            return;
        }
        for shell in self.window_list.shells_since(SHELL_VERSION) {
            shell.screenshot_failed(id);
        }
    }

    #[cfg(test)]
    /// Hands a picture of the primary monitor to the shell as a sealed memfd (the old
    /// sash_shell_v1 events). False if it could not be made.
    pub fn deliver_screenshot(&mut self, id: u32, kind: Kind, picture: &Picture) -> bool {
        self.deliver_screenshot_of(id, kind, picture, 0, false)
    }

    /// Hands a picture of monitor `m` to the shell: on sash_shell_v1 for the primary
    /// (unless it was asked through an output object), and on monitor `m`'s
    /// sash_shell_output_v1 objects for any other monitor or when asked there.
    pub fn deliver_screenshot_of(
        &mut self,
        id: u32,
        kind: Kind,
        picture: &Picture,
        m: usize,
        via_output: bool,
    ) -> bool {
        let fd = match sealed_memfd(&picture.pixels) {
            Ok(fd) => fd,
            Err(err) => {
                tracing::warn!(%err, "screenshot: the memfd failed");
                self.screenshot_failed(id);
                return false;
            }
        };
        // The tool's picture (a key's region) comes with the windows drawn on it.
        let windows = if id == 0 && kind == Kind::Region {
            let _view = self.windows.view(m);
            self.shot_windows(Size::from((picture.width, picture.height)))
        } else {
            Vec::new()
        };
        let mut sent = false;
        if via_output || m != 0 {
            use std::os::fd::AsFd;
            for object in self.shell_outputs_for(m) {
                for (identifier, r) in &windows {
                    object.screenshot_window(identifier.clone(), r.x, r.y, r.w, r.h);
                }
                object.screenshot(id, kind.wire(), fd.as_fd(), picture.width, picture.height);
                sent = true;
            }
            if !sent {
                self.screenshot_failed(id);
            } else {
                self.screenshots.delivered += 1;
                record!(self, "screenshot_taken", "kind" => format!("{kind:?}"));
            }
            return sent;
        }
        for shell in self.window_list.shells_since(SHELL_VERSION) {
            if shell.is_alive() {
                use std::os::fd::AsFd;
                if shell.version() >= WINDOWS_VERSION {
                    for (identifier, r) in &windows {
                        shell.screenshot_window(identifier.clone(), r.x, r.y, r.w, r.h);
                    }
                }
                shell.screenshot(id, kind.wire(), fd.as_fd(), picture.width, picture.height);
                sent = true;
            }
        }
        if sent {
            self.screenshots.delivered += 1;
            record!(self, "screenshot_taken", "kind" => format!("{kind:?}"));
        }
        sent
    }

    /// Takes the waiting requests whose frame this is, oldest first; expired ones and,
    /// while the session lock is active, all of them are refused.
    fn take_wanted(&mut self) -> Vec<Wanted> {
        let wanted = std::mem::take(&mut self.screenshots.pending);
        let mut out = Vec::new();
        for w in wanted {
            if self.session_lock.active() || w.asked.elapsed() > EXPIRES {
                tracing::debug!(kind = ?w.kind, "screenshot dropped: locked or expired");
                self.screenshot_failed(w.id);
            } else {
                out.push(w);
            }
        }
        out
    }

    /// Tests (no renderer): what a frame does first, dropping the requests that may
    /// not be served; the rest stay waiting.
    #[cfg(test)]
    pub fn screenshot_frame_for_tests(&mut self) {
        let kept = self.take_wanted();
        self.screenshots.pending = kept;
    }

    /// The windows drawn on the shown workspace, topmost first (at most MAX_WINDOWS),
    /// with their frames in the picture's pixels (`size`, the output's), clipped to it;
    /// windows the shell does not know or wholly outside are left out.
    pub fn shot_windows(&self, size: Size<i32, Physical>) -> Vec<(String, Rect)> {
        if self.session_lock.active() {
            return Vec::new();
        }
        self.visible_windows()
            .iter()
            .rev()
            .filter_map(|v| {
                let identifier = self.window_list.identifier(v.id)?;
                let rect = self.window_shot_rect(v.id, size)?;
                Some((identifier, rect))
            })
            .take(MAX_WINDOWS)
            .collect()
    }

    /// Where a window shot is cut from the output picture (buffer pixels at the output's
    /// scale, placed as the window is drawn), clamped to the output. None when the
    /// window is gone or off the output.
    pub fn window_shot_rect(&self, id: WindowId, size: Size<i32, Physical>) -> Option<Rect> {
        let visible = self.visible_windows().into_iter().find(|v| v.id == id)?;
        let px = self.px(self.output_scale());
        let o = self.windows.layout.frame(id, px).map_or_else(
            || crate::layout::gaps::to_physical(visible.outer, px),
            |f| f.physical,
        );
        let x0 = o.loc.x.max(0);
        let y0 = o.loc.y.max(0);
        let x1 = (o.loc.x + o.size.w).min(size.w);
        let y1 = (o.loc.y + o.size.h).min(size.h);
        (x1 > x0 && y1 > y0).then(|| Rect::new(x0, y0, x1 - x0, y1 - y0))
    }
}

/// Serves the waiting screenshots with the backend's renderer, after a frame (both
/// backends; `size` is the output in physical pixels, drawn at the output's scale).
pub fn serve(state: &mut Sash, renderer: &mut GlesRenderer, size: Size<i32, Physical>) {
    // Screen capture frames waiting for this frame (image_capture.rs).
    crate::image_capture::serve(state, renderer, size);
    serve_on(state, renderer, size, 0);
}

/// Serves the waiting screenshots of monitor `m` (its output's physical `size`), drawn
/// with that monitor viewed (monitors.rs). Requests of other monitors keep waiting for
/// their own output's frame.
pub fn serve_on(
    state: &mut Sash,
    renderer: &mut GlesRenderer,
    size: Size<i32, Physical>,
    m: usize,
) {
    if !state.screenshots.is_pending() {
        return;
    }
    let Some(id) = state.windows.monitors().get(m).map(|monitor| monitor.id) else {
        return;
    };
    let (mine, others): (Vec<Wanted>, Vec<Wanted>) = state
        .take_wanted()
        .into_iter()
        .partition(|w| w.monitor == id);
    state.screenshots.pending = others;
    for wanted in mine {
        let start = Instant::now();
        let view = state.windows.view(m);
        let result = match (wanted.kind, wanted.window) {
            (Kind::Window, Some(id)) => match state.window_shot_rect(id, size) {
                Some(rect) => take(renderer, state, size, Shot::Window(id), rect),
                None => Err("the window is gone".into()),
            },
            (Kind::Window, None) => Err("no window".into()),
            _ => take(
                renderer,
                state,
                size,
                Shot::Screen,
                Rect::new(0, 0, size.w, size.h),
            ),
        };
        drop(view);
        match result {
            Ok(picture) => {
                let drawn = start.elapsed();
                state.deliver_screenshot_of(wanted.id, wanted.kind, &picture, m, wanted.via_output);
                tracing::debug!(
                    kind = ?wanted.kind,
                    w = picture.width,
                    h = picture.height,
                    draw_us = drawn.as_micros() as u64,
                    total_us = start.elapsed().as_micros() as u64,
                    "screenshot taken"
                );
            }
            Err(err) => {
                tracing::warn!(%err, kind = ?wanted.kind, "screenshot failed");
                state.screenshot_failed(wanted.id);
            }
        }
    }
}

/// Draws `shot` offscreen at the output's size (transparent where nothing is) and
/// reads back `cut` (buffer pixels).
pub fn take(
    renderer: &mut GlesRenderer,
    state: &Sash,
    size: Size<i32, Physical>,
    shot: Shot,
    cut: Rect,
) -> Result<Picture, Box<dyn Error>> {
    if state.session_lock.active() {
        return Err("the session is locked".into());
    }
    let buffer_size = Size::<i32, Buffer>::from((size.w, size.h));
    // ABGR8888 is R, G, B, A in memory.
    let mut target: GlesTexture = renderer.create_buffer(Fourcc::Abgr8888, buffer_size)?;
    let elements = render::shot_elements(state, renderer, state.output_scale(), shot);
    // A window alone has transparent corners; the screen has the page colour where
    // nothing is, as on screen.
    let clear = match shot {
        Shot::Window(_) => [0.0; 4],
        _ => render::clear_color(state),
    };
    let mapping = {
        let mut framebuffer = renderer.bind(&mut target)?;
        let mut damage = OutputDamageTracker::new(size, state.output_scale(), Transform::Normal);
        damage.render_output(renderer, &mut framebuffer, 0, &elements, clear)?;
        renderer.copy_framebuffer(
            &framebuffer,
            Rectangle::new((cut.x, cut.y).into(), (cut.w, cut.h).into()),
            Fourcc::Abgr8888,
        )?
    };
    let pixels = renderer.map_texture(&mapping)?.to_vec();
    if pixels.len() != (cut.w * cut.h * 4) as usize {
        return Err("the read back has the wrong size".into());
    }
    Ok(Picture {
        width: cut.w,
        height: cut.h,
        pixels,
    })
}

/// `bytes` in a new memfd, sealed against every change (the shell reads it as it is).
pub fn sealed_memfd(bytes: &[u8]) -> Result<OwnedFd, Box<dyn Error>> {
    use nix::{
        fcntl::{FcntlArg, SealFlag, fcntl},
        sys::memfd::{MFdFlags, memfd_create},
    };
    let fd = memfd_create(
        c"sash-screenshot",
        MFdFlags::MFD_CLOEXEC | MFdFlags::MFD_ALLOW_SEALING,
    )?;
    let mut file = std::fs::File::from(fd);
    file.write_all(bytes)?;
    let fd = OwnedFd::from(file);
    fcntl(
        &fd,
        FcntlArg::F_ADD_SEALS(
            SealFlag::F_SEAL_SHRINK
                | SealFlag::F_SEAL_GROW
                | SealFlag::F_SEAL_WRITE
                | SealFlag::F_SEAL_SEAL,
        ),
    )?;
    Ok(fd)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::FileExt;

    #[test]
    fn the_memfd_holds_the_bytes_and_is_sealed() {
        let bytes: Vec<u8> = (0..4096u32).map(|i| (i % 251) as u8).collect();
        let fd = sealed_memfd(&bytes).unwrap();
        let file = std::fs::File::from(fd);
        let mut back = vec![0u8; bytes.len()];
        // From offset 0 (the writer's offset is at the end).
        file.read_exact_at(&mut back, 0).unwrap();
        assert_eq!(back, bytes);
        assert_eq!(file.metadata().unwrap().len(), bytes.len() as u64);
        // Sealed: neither written, grown nor shrunk.
        assert!(file.write_at(b"x", 0).is_err());
        assert!(file.set_len(1).is_err());
        assert!(file.set_len(8192).is_err());
    }
}
