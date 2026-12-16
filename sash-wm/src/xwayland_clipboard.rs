// SPDX-License-Identifier: Apache-2.0

//! The clipboard between X11 apps and Wayland apps (owner, 2026-12-16: an exception to
//! "sash-wm never touches a payload", for X11 transfers only).
//!
//! - X11 to Wayland: an X11 app's CLIPBOARD becomes the Sash selection only when it is
//!   set while an X11 window has keyboard focus (the M10 rule: only the focused client
//!   sets the selection). Its MIME types go through the M10 limits (MimeList). A
//!   Wayland client reads it through its ordinary offer (focus, current selection,
//!   offered type, the receive rate); Smithay's X11 window manager then writes the X11
//!   data into the reader's pipe, inside sash-wm, without blocking.
//! - Wayland to X11: while an X11 window has keyboard focus, the Sash selection is
//!   announced to the X server as owned by the window manager; when the keyboard
//!   leaves X11, the announcement is withdrawn. An X client's read is allowed only
//!   while an X11 window has the keyboard, for a type the source offers, within the
//!   receive rate; the source writes into a pipe whose other end Smithay reads (again
//!   in sash-wm) into the X property.
//! - Every X client can read what the window manager announces, not only the focused
//!   one: inherent to X11 (a known limit). PRIMARY is never bridged (no primary
//!   selection, M10).
//! - Payloads and MIME names are never logged or recorded (Smithay's own log lines that
//!   name MIME types are capped, main.rs).

use std::os::fd::{AsFd, OwnedFd};

use smithay::{reexports::wayland_server::Resource, wayland::selection::SelectionTarget};

use crate::{
    data_device::{
        limits::{MimeList, ReceiveRate},
        source_data,
    },
    state::Sash,
};

/// The bridge's state.
#[derive(Default)]
pub struct Bridge {
    /// The Wayland source announced to X11 (by object id), if any.
    announced: Option<smithay::reexports::wayland_server::backend::ObjectId>,
    /// X clients' reads of the Wayland selection (the M10 receive rate, for all of
    /// them together: they share one connection to sash-wm).
    reads: ReceiveRate,
    /// The clock for the rate.
    epoch: Option<std::time::Instant>,
}

impl Bridge {
    fn now(&mut self) -> std::time::Duration {
        self.epoch
            .get_or_insert_with(std::time::Instant::now)
            .elapsed()
    }
}

impl Sash {
    /// Whether X11 may read the clipboard now: CLIPBOARD only, while an X11 window has
    /// the keyboard.
    pub fn x11_may_use_selection(&self, selection: SelectionTarget) -> bool {
        selection == SelectionTarget::Clipboard && self.x11_has_keyboard()
    }

    /// An X11 app set (`Some`) or cleared (`None`) a selection.
    pub fn x11_set_selection(&mut self, selection: SelectionTarget, mimes: Option<Vec<String>>) {
        if selection != SelectionTarget::Clipboard {
            return;
        }
        match mimes {
            Some(names) => {
                if !self.x11_has_keyboard() {
                    tracing::debug!("an X11 selection set without keyboard focus: ignored");
                    return;
                }
                let mut list = MimeList::default();
                for name in names {
                    if let Err(refusal) = list.add(name) {
                        tracing::debug!(?refusal, "X11 MIME type not added: limit");
                    }
                }
                self.xwayland.clipboard.announced = None;
                self.set_x11_selection(Some(list));
            }
            None => {
                if self.clipboard.x11_selection().is_some() {
                    self.set_x11_selection(None);
                }
            }
        }
    }

    /// A Wayland client reads the X11 selection: the bridge copies it into `fd`.
    pub fn x11_send_selection(&mut self, mime_type: String, fd: OwnedFd) {
        let handle = self.loop_handle.clone();
        if let Some(wm) = self.xwayland.wm.as_mut()
            && let Err(err) = wm.send_selection(SelectionTarget::Clipboard, mime_type, fd, handle)
        {
            tracing::debug!(%err, "X11 selection transfer refused");
        }
    }

    /// An X client reads the Wayland selection: `fd` goes to the source (whose bytes
    /// Smithay moves into the X property), or is closed.
    pub fn x11_reads_selection(
        &mut self,
        selection: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
    ) {
        if !self.x11_may_use_selection(selection) {
            return;
        }
        let Some(source) = self
            .clipboard
            .wayland_selection()
            .filter(|s| s.is_alive())
            .cloned()
        else {
            return;
        };
        if !source_data(&source).has_mime(&mime_type) {
            tracing::debug!("X11 read refused: a MIME type the source does not offer");
            return;
        }
        let now = self.xwayland.clipboard.now();
        if !self.xwayland.clipboard.reads.allow(now) {
            self.clipboard.receives_refused += 1;
            tracing::debug!("X11 read refused: rate limit");
            return;
        }
        source.send(mime_type, fd.as_fd());
    }

    /// The keyboard moved, or the selection changed: the Wayland selection is
    /// announced to X11 while an X11 window has the keyboard, and withdrawn otherwise.
    pub fn x11_clipboard_focus_changed(&mut self) {
        if self.xwayland.wm.is_none() {
            return;
        }
        let want = self
            .clipboard
            .wayland_selection()
            .filter(|_| self.x11_has_keyboard())
            .cloned();
        let want_id = want.as_ref().map(|s| s.id());
        if want_id == self.xwayland.clipboard.announced {
            return;
        }
        // An X11 app's own selection is never withdrawn by the bridge.
        if want.is_none() && self.clipboard.x11_selection().is_some() {
            self.xwayland.clipboard.announced = None;
            return;
        }
        let mimes = want.as_ref().map(|s| source_data(s).mime_names());
        let Some(wm) = self.xwayland.wm.as_mut() else {
            return;
        };
        if let Err(err) = wm.new_selection(SelectionTarget::Clipboard, mimes) {
            tracing::debug!(%err, "X11 clipboard not updated");
            return;
        }
        self.xwayland.clipboard.announced = want_id;
    }

    /// Xwayland went away: its selection ends.
    pub fn x11_clipboard_gone(&mut self) {
        self.xwayland.clipboard.announced = None;
        if self.clipboard.x11_selection().is_some() {
            self.set_x11_selection(None);
        }
    }
}
