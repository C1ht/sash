// SPDX-License-Identifier: Apache-2.0

//! Tells the compositor where the text cursor is (zwp_text_input_v3), so the emoji
//! picker opens beside it, and takes the text it puts in (owner, 2026-12-22). Only the
//! place and whether it is a password are said, never what is in the field.

use smithay_client_toolkit::reexports::{
    client::{Connection, Dispatch, QueueHandle, globals::GlobalList, protocol::wl_seat::WlSeat},
    protocols::wp::text_input::zv3::client::{
        zwp_text_input_manager_v3::{self, ZwpTextInputManagerV3},
        zwp_text_input_v3::{self, ContentHint, ContentPurpose, ZwpTextInputV3},
    },
};

use super::{App, Inner, bind_optional};
use crate::{geometry::Rect, input::Input};

/// A surface's text cursor (its logical coordinates).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextCursor {
    pub rect: Rect,
    /// A password is typed here.
    pub secret: bool,
}

pub(super) struct TextInput {
    manager: Option<ZwpTextInputManagerV3>,
    input: Option<ZwpTextInputV3>,
    /// The compositor has it on a surface of this app.
    entered: bool,
    sent: Option<TextCursor>,
    /// Text committed since the last `done`.
    pending: Option<String>,
}

impl TextInput {
    pub fn bind<A: App>(globals: &GlobalList, qh: &QueueHandle<Inner<A>>) -> Self {
        Self {
            manager: bind_optional::<ZwpTextInputManagerV3, A>(globals, qh),
            input: None,
            entered: false,
            sent: None,
            pending: None,
        }
    }

    pub fn seat<A: App>(&mut self, seat: &WlSeat, qh: &QueueHandle<Inner<A>>) {
        if self.input.is_none() {
            self.input = self
                .manager
                .as_ref()
                .map(|m| m.get_text_input(seat, qh, ()));
        }
    }
}

impl<A: App> Inner<A> {
    /// Says what changed of the text cursor, once per turn of the loop.
    pub(super) fn text_cursor_update(&mut self) {
        if !self.text_input.entered {
            return;
        }
        let cursor = self.keyboard_on.and_then(|s| self.app.text_cursor(s));
        let state = &mut self.text_input;
        let (Some(input), true) = (&state.input, cursor != state.sent) else {
            return;
        };
        match cursor {
            Some(cursor) => {
                // Another kind of field starts over; a moved cursor only moves.
                if state.sent.is_none_or(|s| s.secret != cursor.secret) {
                    input.enable();
                    let (hint, purpose) = if cursor.secret {
                        (
                            ContentHint::HiddenText | ContentHint::SensitiveData,
                            ContentPurpose::Password,
                        )
                    } else {
                        (ContentHint::None, ContentPurpose::Normal)
                    };
                    input.set_content_type(hint, purpose);
                }
                let r = cursor.rect;
                input.set_cursor_rectangle(r.x, r.y, r.w, r.h);
            }
            None => input.disable(),
        }
        input.commit();
        state.sent = cursor;
    }
}

impl<A: App> Dispatch<ZwpTextInputV3, ()> for Inner<A> {
    fn event(
        inner: &mut Self,
        _: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_text_input_v3::Event;
        let state = &mut inner.text_input;
        match event {
            Event::Enter { .. } => {
                state.entered = true;
                state.sent = None;
            }
            Event::Leave { .. } => {
                state.entered = false;
                state.sent = None;
                state.pending = None;
            }
            Event::CommitString { text } => state.pending = text,
            Event::Done { .. } => {
                let text = state.pending.take().filter(|t| {
                    // As typed text: nothing empty, no control characters.
                    !t.is_empty() && !t.chars().any(char::is_control)
                });
                if let (Some(text), Some(surface)) = (text, inner.keyboard_on) {
                    inner.input(surface, Input::Text(text));
                    inner.draw_all();
                }
            }
            _ => {}
        }
    }
}

impl<A: App> Dispatch<ZwpTextInputManagerV3, ()> for Inner<A> {
    fn event(
        _: &mut Self,
        _: &ZwpTextInputManagerV3,
        _: zwp_text_input_manager_v3::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
