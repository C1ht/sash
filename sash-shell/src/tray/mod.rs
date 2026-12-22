// SPDX-License-Identifier: Apache-2.0

//! The tray (CLAUDE.md, "The tray"; docs/tray-investigation.md): apps' status items
//! (StatusNotifierItem) on the session bus. sash-shell is the watcher and the host
//! ([`watcher`]); this module holds what the UI thread keeps: each item checked and
//! capped. Which icons are in the dock's tray and which in the popup is the user's
//! choice ([`places`]); [`popup`] is that popup and the label over an icon.
//!
//! Any program on the session bus can register an item: nothing says whose it is.
//! Titles are client text, never logged or recorded; icons are theme names or checked
//! pixmaps, never file paths (IconThemePath is not read).

use std::sync::Arc;

use sash_text::ClientText;

use crate::notifications::{self, NoteIcon};

pub mod menu;
pub mod places;
pub mod popup;
pub mod watcher;

/// Items one bus connection may register.
pub const PER_CONNECTION: usize = 3;
/// Items in all.
pub const TOTAL: usize = 34;
/// Re-reads of one item per second (more are merged).
pub const PER_SECOND: u32 = 13;
/// Pixmap sizes looked at per property.
pub const PIXMAPS: usize = 8;
/// A pixmap's side at most (as for notification image-data).
pub const PIXMAP_SIDE: i32 = 1024;
/// A picture is kept at most this size.
pub const PIXMAP_KEPT: u32 = 89;
/// The size a pixmap is chosen for: 21 px at scale 2.
const TARGET: i32 = 42;

/// An item's status (the spec's three; anything else counts as Active).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Passive,
    Active,
    NeedsAttention,
}

impl Status {
    pub fn parse(value: &str) -> Status {
        match value {
            "Passive" => Status::Passive,
            "NeedsAttention" => Status::NeedsAttention,
            _ => Status::Active,
        }
    }
}

/// One tray item as the UI keeps it.
#[derive(Clone)]
pub struct Item {
    /// Sash's own key for it (registration order).
    pub key: u64,
    /// What its place is remembered by: its id and its program (never shown or written
    /// down, only hashed; `places`).
    pub identity: Arc<[u8]>,
    pub id: ClientText,
    pub title: ClientText,
    /// What the app says it is doing (its ToolTip), one line.
    pub status_line: ClientText,
    pub status: Status,
    pub icon: NoteIcon,
    pub attention_icon: NoteIcon,
    /// Drawn over the icon's lower right corner.
    pub overlay: NoteIcon,
    /// A left click opens its menu instead of activating it (menus: T2).
    pub item_is_menu: bool,
    /// It has a dbusmenu menu (T2).
    pub has_menu: bool,
}

impl std::fmt::Debug for Item {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Item({}, {:?})", self.key, self.status)
    }
}

impl Item {
    /// The icon to draw: the attention icon while it needs attention, if it has one.
    pub fn shown_icon(&self) -> &NoteIcon {
        match (&self.attention_icon, self.status) {
            (NoteIcon::None, _) | (_, Status::Passive | Status::Active) => &self.icon,
            (attention, Status::NeedsAttention) => attention,
        }
    }
}

/// A theme icon name from an app: never a path or a URI.
pub fn icon_name(name: &str) -> NoteIcon {
    notifications::icon_name(name).map_or(NoteIcon::None, NoteIcon::Name)
}

/// A pixmap property (a(iiay): width, height, ARGB32 in network byte order): the
/// first [`PIXMAPS`] entries are looked at; those whose fields agree, the smallest at
/// least [`TARGET`] wide (else the largest), as premultiplied RGBA kept at most
/// [`PIXMAP_KEPT`] square.
pub fn pixmap(entries: &[(i32, i32, Vec<u8>)]) -> NoteIcon {
    let valid = entries.iter().take(PIXMAPS).filter(|(w, h, data)| {
        (1..=PIXMAP_SIDE).contains(w)
            && (1..=PIXMAP_SIDE).contains(h)
            && data.len() == *w as usize * *h as usize * 4
    });
    let mut best: Option<&(i32, i32, Vec<u8>)> = None;
    for entry in valid {
        let side = entry.0.max(entry.1);
        best = Some(match best {
            None => entry,
            Some(b) => {
                let b_side = b.0.max(b.1);
                let better = match (side >= TARGET, b_side >= TARGET) {
                    (true, true) => side < b_side,
                    (true, false) => true,
                    (false, true) => false,
                    (false, false) => side > b_side,
                };
                if better { entry } else { b }
            }
        });
    }
    let Some((w, h, data)) = best else {
        return NoteIcon::None;
    };
    let (w, h) = (*w as u32, *h as u32);
    // ARGB, big-endian, straight alpha: to RGBA, premultiplied.
    let mut rgba = Vec::with_capacity(data.len());
    for &[a, r, g, b] in data.as_chunks::<4>().0 {
        let pre = |c: u8| ((u16::from(c) * u16::from(a) + 127) / 255) as u8;
        rgba.extend_from_slice(&[pre(r), pre(g), pre(b), a]);
    }
    let (kw, kh) = notifications::fit(w, h, PIXMAP_KEPT);
    let (rgba, w, h) = if (kw, kh) == (w, h) {
        (rgba, w, h)
    } else {
        (notifications::resize(&rgba, w, h, kw, kh), kw, kh)
    };
    NoteIcon::Image {
        width: w,
        height: h,
        rgba: Arc::from(rgba),
    }
}

/// A tooltip's text as the label's one line: its first line with text, without markup.
pub fn status_line(tooltip: &str) -> ClientText {
    // Looked at no further than client text is kept.
    let end = tooltip.floor_char_boundary(4096);
    let text = tooltip[..end].replace("<br>", "\n").replace("<br/>", "\n");
    text.lines()
        .map(|l| sash_text::StyledText::from_markup(l.trim()).text().clone())
        .find(|l| !l.is_empty())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests;
