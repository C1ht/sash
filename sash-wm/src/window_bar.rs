// SPDX-License-Identifier: Apache-2.0

//! A first-party app's own things in the window bar (owner, 2026-12-25; docs/design.md,
//! "WINDOW BAR"; sash_window_bar_v1).
//!
//! The bar stays sash-wm's: its tone is drawn behind the app's surface and the three
//! buttons over it (decorations.rs), so an app that hangs can still be moved, minimised and
//! closed. The app's surface starts at the bar's top; it names the rectangles of its things
//! and gets the pointer there only. Offered only to the apps sash-wm started itself.

use smithay::reexports::wayland_server::{
    Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, backend::ClientId,
    protocol::wl_surface::WlSurface,
};

use crate::{
    layout::{Rect, WindowId, decor},
    sash_protocols::window_bar::{
        sash_window_bar_v1::{self, SashWindowBarV1},
        sash_window_row_v1::{self, SashWindowRowV1},
    },
    state::Sash,
};

/// Things of one bar, at most (more are left out: that part of the bar drags the window).
pub const MAX_ITEMS: usize = 64;

/// The width at the bar's left end that is the buttons'.
pub const BUTTONS_WIDTH: i32 = decor::SLOTS * decor::BUTTON;

/// A window's bar as its app fills it.
#[derive(Debug)]
pub struct Row {
    object: SashWindowRowV1,
    /// Where the app's things are, in its surface's coordinates.
    pub items: Vec<Rect>,
    /// The colour behind the row and the buttons, if the app gave one (version 2).
    pub tone: Option<sash_theme::Color>,
    /// In a tile the row is content, not a bar (version 2).
    pub content: bool,
    /// The width last told to be the buttons' (None: not told yet).
    told: Option<i32>,
}

impl Row {
    /// Tells the app the width of the buttons when it changed. Returns whether it did: a
    /// configure has to follow.
    pub fn tell(&mut self, width: i32) -> bool {
        if self.told == Some(width) {
            return false;
        }
        self.told = Some(width);
        self.object.buttons(width);
        true
    }
}

pub fn advertise(display: &DisplayHandle) {
    display.create_global::<Sash, SashWindowBarV1, ()>(2, ());
}

/// The colour of a set_tone; None: the compositor's own.
fn parse_tone(argb: u32) -> Option<sash_theme::Color> {
    let percent = ((argb >> 24) * 100 + 127) / 255;
    (percent > 0).then(|| sash_theme::Color::hex(argb & 0xFF_FFFF).at(percent as u8))
}

/// The rectangles of a set_items array: None when it is not whole rectangles. Empty and
/// absurd ones are left out.
fn parse_items(bytes: &[u8]) -> Option<Vec<Rect>> {
    if !bytes.len().is_multiple_of(16) {
        return None;
    }
    let int = |b: &[u8]| i32::from_ne_bytes([b[0], b[1], b[2], b[3]]);
    let limit = 1 << 16;
    Some(
        bytes
            .as_chunks::<16>()
            .0
            .iter()
            .map(|b| {
                Rect::new(
                    int(&b[0..4]),
                    int(&b[4..8]),
                    int(&b[8..12]),
                    int(&b[12..16]),
                )
            })
            .filter(|r| {
                (1..=limit).contains(&r.w)
                    && (1..=limit).contains(&r.h)
                    && (-limit..=limit).contains(&r.x)
                    && (-limit..=limit).contains(&r.y)
            })
            .take(MAX_ITEMS)
            .collect(),
    )
}

impl Sash {
    /// The row object's own row, if it is still its window's.
    fn row_of(&mut self, resource: &SashWindowRowV1, surface: &WlSurface) -> Option<&mut Row> {
        let id = self.windows.by_surface(surface)?.id;
        let row = self.windows.by_id_mut(id)?.row.as_mut()?;
        (row.object == *resource).then_some(row)
    }

    /// Window `id`'s bar is filled by its app, or the ordinary one again.
    fn set_row(&mut self, id: WindowId, row: Option<Row>) {
        let on = row.is_some();
        let Some(managed) = self.windows.by_id_mut(id) else {
            return;
        };
        managed.row = row;
        let configured = managed
            .window
            .toplevel()
            .is_some_and(|t| t.is_initial_configure_sent());
        if let Some(layout) = self.windows.layout_of_mut(id) {
            layout.set_row(id, on);
        }
        tracing::debug!(window = id.0, on, "the app fills its window's bar");
        if configured {
            self.windows.reply_due(id);
            self.arrange();
        }
    }
}

impl GlobalDispatch<SashWindowBarV1, ()> for Sash {
    fn bind(
        _state: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<SashWindowBarV1>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
        crate::limits::count_bind(dh, client);
    }

    fn can_view(client: Client, _: &()) -> bool {
        crate::trust::fills_bars(&client)
    }
}

impl Dispatch<SashWindowBarV1, ()> for Sash {
    fn request(
        state: &mut Self,
        _client: &Client,
        resource: &SashWindowBarV1,
        request: sash_window_bar_v1::Request,
        _: &(),
        _dh: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            sash_window_bar_v1::Request::Destroy => {}
            sash_window_bar_v1::Request::GetRow { id, surface } => {
                let object = data_init.init(id, surface.clone());
                let window = state
                    .windows
                    .by_surface(&surface)
                    .filter(|m| m.window.toplevel().is_some())
                    .map(|m| (m.id, m.row.is_some()));
                match window {
                    None => resource.post_error(
                        sash_window_bar_v1::Error::NotAToplevel,
                        "get_row needs a surface with the xdg_toplevel role",
                    ),
                    Some((_, true)) => resource.post_error(
                        sash_window_bar_v1::Error::AlreadyFilled,
                        "the window already has a row",
                    ),
                    Some((id, false)) => state.set_row(
                        id,
                        Some(Row {
                            object,
                            items: Vec::new(),
                            tone: None,
                            content: false,
                            told: None,
                        }),
                    ),
                }
            }
        }
    }
}

impl Dispatch<SashWindowRowV1, WlSurface> for Sash {
    fn request(
        state: &mut Self,
        client: &Client,
        resource: &SashWindowRowV1,
        request: sash_window_row_v1::Request,
        surface: &WlSurface,
        _dh: &DisplayHandle,
        _data_init: &mut DataInit<'_, Self>,
    ) {
        match request {
            // The rest is in `destroyed`.
            sash_window_row_v1::Request::Destroy => {}
            sash_window_row_v1::Request::SetItems { rectangles } => {
                let Some(items) = parse_items(&rectangles) else {
                    resource.post_error(
                        sash_window_row_v1::Error::InvalidItems,
                        "set_items needs four int32 for each rectangle",
                    );
                    return;
                };
                if let Some(row) = state.row_of(resource, surface)
                    && row.items != items
                {
                    row.items = items;
                    // What is under a still pointer may be the app's now, or the bar's.
                    state.schedule_pointer_refresh();
                }
            }
            sash_window_row_v1::Request::SetTone { argb } => {
                let tone = parse_tone(argb);
                if let Some(row) = state.row_of(resource, surface)
                    && row.tone != tone
                {
                    row.tone = tone;
                    state.request_redraw();
                }
            }
            sash_window_row_v1::Request::NewWindow => {
                let focused = state
                    .windows
                    .by_surface(surface)
                    .is_some_and(|m| Some(m.id) == state.windows.focused());
                let app = client
                    .get_data::<crate::clients::ClientState>()
                    .and_then(|c| c.privileged.as_ref())
                    .and_then(|p| crate::trust::App::of_role(p.role));
                match app {
                    Some(app) if focused => {
                        state.start_app(app, true);
                    }
                    _ => tracing::debug!("new_window from a window without the keyboard ignored"),
                }
            }
            sash_window_row_v1::Request::SetContent { content } => {
                let content = content != 0;
                if let Some(row) = state.row_of(resource, surface)
                    && row.content != content
                {
                    row.content = content;
                    state.schedule_pointer_refresh();
                    state.request_redraw();
                }
            }
        }
    }

    fn destroyed(
        state: &mut Self,
        _client: ClientId,
        resource: &SashWindowRowV1,
        surface: &WlSurface,
    ) {
        // The window may be gone already, or have a newer row.
        let id = state
            .windows
            .by_surface(surface)
            .filter(|m| m.row.as_ref().is_some_and(|r| r.object == *resource))
            .map(|m| m.id);
        if let Some(id) = id {
            state.set_row(id, None);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(rects: &[[i32; 4]]) -> Vec<u8> {
        rects
            .iter()
            .flatten()
            .flat_map(|v| v.to_ne_bytes())
            .collect()
    }

    #[test]
    fn a_tone_with_no_alpha_is_the_compositors() {
        assert_eq!(parse_tone(0x00FF_FFFF), None);
        let red = sash_theme::Color::hex(0x7E2036);
        assert_eq!(parse_tone(0xFF7E_2036), Some(red));
        assert_eq!(parse_tone(0xE67E_2036), Some(red.at(90)));
    }

    #[test]
    fn items_are_whole_rectangles_and_bounded() {
        assert_eq!(parse_items(&[]), Some(vec![]));
        assert_eq!(parse_items(&[0; 15]), None);
        assert_eq!(
            parse_items(&bytes(&[[113, 3, 28, 28], [0, 0, 0, 9], [1, 1, -4, 2]])),
            Some(vec![Rect::new(113, 3, 28, 28)]),
            "empty and negative ones are left out"
        );
        assert_eq!(
            parse_items(&bytes(&[[i32::MAX, 0, i32::MAX, 5]])),
            Some(vec![]),
            "nothing that could overflow"
        );
        let many = vec![[1, 1, 1, 1]; 3 * MAX_ITEMS];
        assert_eq!(parse_items(&bytes(&many)).unwrap().len(), MAX_ITEMS);
    }
}
