// SPDX-License-Identifier: Apache-2.0

//! The test client's text-input (tests only): a text field, and the characters its
//! keys type by the keymap it was last sent.

use std::os::fd::OwnedFd;

use smithay::input::keyboard::xkb;
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, delegate_noop};
use wayland_protocols::wp::text_input::zv3::client::{
    zwp_text_input_manager_v3::ZwpTextInputManagerV3,
    zwp_text_input_v3::{self, ContentHint, ContentPurpose, ZwpTextInputV3},
};

use super::{Events, TestClient};

#[derive(Default)]
pub struct TextEvents {
    /// Whether the text input is on a surface now.
    pub entered: bool,
    pub enters: u32,
    /// The text committed and the serial of each `done`.
    pub committed: Vec<String>,
    pub done: Vec<u32>,
    /// The keymap last sent (its text: xkb's own types cannot move between threads),
    /// the modifiers, how many keymaps came, and what the keys pressed since typed.
    pub keymap: String,
    pub mods: [u32; 4],
    pub keymaps: u32,
    pub typed: String,
}

impl TextEvents {
    pub fn set_keymap(&mut self, fd: OwnedFd, size: u32) {
        use std::os::unix::fs::FileExt;
        let mut text = vec![0; size as usize];
        let read = std::fs::File::from(fd)
            .read_at(&mut text, 0)
            .expect("the keymap");
        text.truncate(read);
        let text = String::from_utf8(text).expect("UTF-8");
        text.trim_end_matches('\0').clone_into(&mut self.keymap);
        self.mods = [0; 4];
        self.keymaps += 1;
    }

    pub fn key(&mut self, code: u32) {
        let keymap = xkb::Keymap::new_from_string(
            &xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
            self.keymap.clone(),
            xkb::KEYMAP_FORMAT_TEXT_V1,
            xkb::KEYMAP_COMPILE_NO_FLAGS,
        )
        .expect("a keymap");
        let mut state = xkb::State::new(&keymap);
        let [depressed, latched, locked, group] = self.mods;
        state.update_mask(depressed, latched, locked, 0, 0, group);
        self.typed.push_str(&state.key_get_utf8((code + 8).into()));
    }
}

impl TestClient {
    pub fn text_input(&mut self) -> ZwpTextInputV3 {
        let manager: ZwpTextInputManagerV3 = self.bind_hint("zwp_text_input_manager_v3");
        let seat = self.seat().expect("a seat");
        let input = manager.get_text_input(&seat, &self.qh(), ());
        self.roundtrip();
        input
    }

    /// The field has the cursor at `caret`.
    pub fn enable_text(
        &mut self,
        input: &ZwpTextInputV3,
        caret: (i32, i32, i32, i32),
        purpose: ContentPurpose,
    ) {
        input.enable();
        input.set_cursor_rectangle(caret.0, caret.1, caret.2, caret.3);
        input.set_content_type(ContentHint::None, purpose);
        input.commit();
        self.roundtrip();
    }
}

impl Dispatch<ZwpTextInputV3, ()> for Events {
    fn event(
        events: &mut Self,
        _: &ZwpTextInputV3,
        event: zwp_text_input_v3::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        use zwp_text_input_v3::Event;
        let text = &mut events.text;
        match event {
            Event::Enter { surface } => {
                assert!(surface.is_alive());
                assert!(!std::mem::replace(&mut text.entered, true), "entered twice");
                text.enters += 1;
            }
            Event::Leave { .. } => assert!(std::mem::take(&mut text.entered), "left twice"),
            Event::CommitString { text: Some(s) } => text.committed.push(s),
            Event::Done { serial } => text.done.push(serial),
            _ => {}
        }
    }
}

delegate_noop!(Events: ignore ZwpTextInputManagerV3);
