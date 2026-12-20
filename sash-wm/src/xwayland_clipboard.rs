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
//! - The clipboard keeper (data_device/keeper.rs) reads an X11 copy through the same
//!   bridge, into its own pipe, so an X11 app's copy stays pasteable after it quits;
//!   a kept copy is announced to X11 and served like a Wayland selection.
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

/// What the bridge announced to X11.
#[derive(Clone, Debug, PartialEq, Eq)]
enum Announced {
    /// A Wayland source (by object id).
    Wayland(smithay::reexports::wayland_server::backend::ObjectId),
    /// The kept copy with this number.
    Kept(u64),
}

/// The bridge's state.
#[derive(Default)]
pub struct Bridge {
    /// What is announced to X11, if anything.
    announced: Option<Announced>,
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

    /// The keeper reads the new X11 selection's `mime_type` into its pipe `fd`.
    pub fn x11_keep_selection(&mut self, mime_type: String, fd: OwnedFd) {
        let handle = self.loop_handle.clone();
        let sent = self.xwayland.wm.as_mut().map(|wm| {
            wm.send_selection(SelectionTarget::Clipboard, mime_type, fd, handle)
                .is_ok()
        });
        if sent != Some(true) {
            self.keeper_abort();
        }
    }

    /// An X client reads the Wayland selection: `fd` goes to the source (whose bytes
    /// Smithay moves into the X property), or the kept copy is written into it, or it
    /// is closed.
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
            let kept = self
                .clipboard
                .kept_selection()
                .filter(|(kept, _)| kept.names().contains(&mime_type))
                .map(|(kept, _)| kept.clone());
            let Some(kept) = kept else {
                return;
            };
            let now = self.xwayland.clipboard.now();
            if !self.xwayland.clipboard.reads.allow(now) {
                self.clipboard.receives_refused += 1;
                tracing::debug!("X11 read refused: rate limit");
                return;
            }
            self.keeper_serve(kept, fd);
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
        let want = if self.x11_has_keyboard() {
            match (
                self.clipboard.wayland_selection(),
                self.clipboard.kept_selection(),
            ) {
                (Some(source), _) => Some((
                    Announced::Wayland(source.id()),
                    source_data(source).mime_names(),
                )),
                (None, Some((kept, generation))) => {
                    Some((Announced::Kept(generation), kept.names().to_vec()))
                }
                (None, None) => None,
            }
        } else {
            None
        };
        let want_id = want.as_ref().map(|(id, _)| id.clone());
        if want_id == self.xwayland.clipboard.announced {
            return;
        }
        // An X11 app's own selection is never withdrawn by the bridge.
        if want.is_none() && self.clipboard.x11_selection().is_some() {
            self.xwayland.clipboard.announced = None;
            return;
        }
        let mimes = want.map(|(_, names)| names);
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
