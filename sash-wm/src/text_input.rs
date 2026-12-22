// SPDX-License-Identifier: Apache-2.0

//! zwp_text_input_manager_v3 (version 1), open to every client: an app says where its
//! text cursor is and whether it is typing a password, and takes text that did not come
//! from a key. Only the emoji picker writes through it (emoji.rs; owner, 2026-12-22):
//! there is no input method.
//!
//! sash-wm's own, not Smithay's: that one says nothing to apps without an input method
//! and does not survive an enum value it does not know. What an app says of the text
//! around its cursor is dropped unread.
//!
//! State is double buffered per object: the requests gather, `commit` applies them, and
//! the number of commits is the serial `done` carries. `enter` and `leave` follow
//! keyboard focus.

use std::sync::Mutex;

use smithay::reexports::{
    wayland_protocols::wp::text_input::zv3::server::{
        zwp_text_input_manager_v3::{self, ZwpTextInputManagerV3},
        zwp_text_input_v3::{self, ContentHint, ContentPurpose, ZwpTextInputV3},
    },
    wayland_server::{
        Client, DataInit, Dispatch, DisplayHandle, GlobalDispatch, New, Resource, WEnum,
        backend::ClientId, protocol::wl_surface::WlSurface,
    },
};

use crate::{layout::Rect, state::Sash};

/// Text inputs one client may have; more are inert (an app needs one per seat).
pub const PER_CLIENT: usize = 16;
/// The largest coordinate or size of a cursor rectangle; beyond it the value is clamped.
const RECT_LIMIT: i32 = 16384;

/// What an app says about the text field that has the keyboard.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Field {
    /// The text cursor, in the focused surface's coordinates; None: not said.
    pub caret: Option<Rect>,
    /// A password, a PIN, or text the app hides.
    pub secret: bool,
}

#[derive(Default)]
struct Pending {
    /// enable or disable since the last commit.
    enabled: Option<bool>,
    caret: Option<Rect>,
    secret: Option<bool>,
}

#[derive(Default)]
struct Inner {
    pending: Pending,
    field: Option<Field>,
    commits: u32,
    entered: Option<WlSurface>,
}

/// One zwp_text_input_v3's state.
#[derive(Default)]
pub struct TextInput(Mutex<Inner>);

#[derive(Default)]
pub struct TextInputs {
    list: Vec<ZwpTextInputV3>,
    focus: Option<WlSurface>,
}

pub fn advertise(display: &DisplayHandle) -> TextInputs {
    display.create_global::<Sash, ZwpTextInputManagerV3, ()>(1, ());
    TextInputs::default()
}

fn inner(input: &ZwpTextInputV3) -> std::sync::MutexGuard<'_, Inner> {
    input
        .data::<TextInput>()
        .expect("a text input's data is TextInput")
        .0
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

fn enter(input: &ZwpTextInputV3, surface: &WlSurface) {
    if input.id().same_client_as(&surface.id()) {
        input.enter(surface);
        inner(input).entered = Some(surface.clone());
    }
}

impl TextInputs {
    /// Keyboard focus moved: leave the old surface, enter the new one.
    pub fn focus_changed(&mut self, focus: Option<&WlSurface>) {
        if self.focus.as_ref() == focus {
            return;
        }
        self.focus = focus.cloned();
        for input in &self.list {
            let left = {
                let mut inner = inner(input);
                // What it said was about the field it left.
                inner.field = None;
                inner.pending = Pending::default();
                inner.entered.take()
            };
            if let Some(old) = left.filter(Resource::is_alive) {
                input.leave(&old);
            }
            if let Some(new) = focus {
                enter(input, new);
            }
        }
    }

    fn of_focus(&self) -> impl Iterator<Item = &ZwpTextInputV3> {
        self.list
            .iter()
            .filter(|i| inner(i).entered.is_some() && inner(i).entered == self.focus)
    }

    /// Whether the focused app talks text-input at all.
    pub fn speaks(&self) -> bool {
        self.of_focus().next().is_some()
    }

    /// The text field with the keyboard, if the focused app says it has one.
    pub fn field(&self) -> Option<Field> {
        self.of_focus().find_map(|i| inner(i).field)
    }

    /// Puts `text` in the focused text field; false: there is none.
    pub fn commit(&self, text: &str) -> bool {
        let Some(input) = self.of_focus().find(|i| inner(i).field.is_some()) else {
            return false;
        };
        let serial = inner(input).commits;
        input.commit_string(Some(text.to_owned()));
        input.done(serial);
        true
    }
}

impl GlobalDispatch<ZwpTextInputManagerV3, ()> for Sash {
    fn bind(
        _state: &mut Self,
        dh: &DisplayHandle,
        client: &Client,
        resource: New<ZwpTextInputManagerV3>,
        _: &(),
        data_init: &mut DataInit<'_, Self>,
    ) {
        data_init.init(resource, ());
        crate::limits::count_bind(dh, client);
    }
}

impl Dispatch<ZwpTextInputManagerV3, ()> for Sash {
    fn request(
        state: &mut Self,
        client: &Client,
        _: &ZwpTextInputManagerV3,
        request: zwp_text_input_manager_v3::Request,
        _: &(),
        _: &DisplayHandle,
        data_init: &mut DataInit<'_, Self>,
    ) {
        let zwp_text_input_manager_v3::Request::GetTextInput { id, seat: _ } = request else {
            return;
        };
        let input = data_init.init(id, TextInput::default());
        let inputs = &mut state.text_inputs;
        let theirs = inputs
            .list
            .iter()
            .filter(|i| i.client().is_some_and(|c| c.id() == client.id()))
            .count();
        if theirs >= PER_CLIENT {
            tracing::warn!(limit = PER_CLIENT, "a text input beyond the limit is inert");
            return;
        }
        if let Some(focus) = &inputs.focus {
            enter(&input, focus);
        }
        inputs.list.push(input);
    }
}

impl Dispatch<ZwpTextInputV3, TextInput> for Sash {
    fn request(
        state: &mut Self,
        _: &Client,
        resource: &ZwpTextInputV3,
        request: zwp_text_input_v3::Request,
        _: &TextInput,
        _: &DisplayHandle,
        _: &mut DataInit<'_, Self>,
    ) {
        use zwp_text_input_v3::Request;
        let mut inner = inner(resource);
        match request {
            // enable starts over: nothing said before it counts.
            Request::Enable => {
                inner.pending = Pending {
                    enabled: Some(true),
                    ..Pending::default()
                }
            }
            Request::Disable => inner.pending.enabled = Some(false),
            Request::SetContentType { hint, purpose } => {
                // Values it does not know say nothing.
                let hidden = matches!(hint, WEnum::Value(h) if h.contains(ContentHint::HiddenText));
                let password = matches!(
                    purpose,
                    WEnum::Value(ContentPurpose::Password | ContentPurpose::Pin)
                );
                inner.pending.secret = Some(hidden || password);
            }
            Request::SetCursorRectangle {
                x,
                y,
                width,
                height,
            } => {
                let at = |v: i32| v.clamp(-RECT_LIMIT, RECT_LIMIT);
                let size = |v: i32| v.clamp(0, RECT_LIMIT);
                inner.pending.caret = Some(Rect::new(at(x), at(y), size(width), size(height)));
            }
            Request::Commit => {
                inner.commits = inner.commits.wrapping_add(1);
                let pending = std::mem::take(&mut inner.pending);
                // Requests while no surface of the app has the keyboard are ignored.
                if inner.entered.is_none() {
                    return;
                }
                match pending.enabled {
                    Some(true) => inner.field = Some(Field::default()),
                    Some(false) => inner.field = None,
                    None => {}
                }
                if let Some(field) = inner.field.as_mut() {
                    if pending.caret.is_some() {
                        field.caret = pending.caret;
                    }
                    if let Some(secret) = pending.secret {
                        field.secret = secret;
                    }
                }
                drop(inner);
                state.emoji_field_changed();
            }
            // The text around the cursor is nobody's business here.
            _ => {}
        }
    }

    fn destroyed(state: &mut Self, _: ClientId, resource: &ZwpTextInputV3, _: &TextInput) {
        state.text_inputs.list.retain(|i| i != resource);
        state.emoji_field_changed();
    }
}
