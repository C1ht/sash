// SPDX-License-Identifier: Apache-2.0

//! The emoji picker (owner, 2026-12-22; docs/design.md, "EMOJI PICKER", mockup 68):
//! sash-wm's half. The shell draws it on a surface that never takes the keyboard, so
//! the app keeps its text cursor; while it is open the keys go to the shell
//! (sash_shell_v1 version 25) and a picked emoji comes back here to be put in the app:
//!
//! - the app says it has a text field (text-input): beside its text cursor, committed;
//! - the app says nothing about its text (X11 apps, some others): beside the pointer,
//!   typed as a key of its own;
//! - nothing to type in: in the middle, and the shell copies the emoji;
//! - a password field: it does not open.
//!
//! What is searched for and picked is the user's: never logged or recorded.

use std::{collections::HashMap, time::Duration};

use smithay::{
    backend::input::KeyState,
    input::keyboard::{KeymapFile, Keysym, ModifiersState, xkb},
    reexports::{
        calloop::timer::{TimeoutAction, Timer},
        wayland_server::{Resource, protocol::wl_keyboard::WlKeyboard},
    },
    utils::{Logical, Point, SERIAL_COUNTER},
};

use crate::{
    layout::Rect,
    sash_protocols::shell::sash_shell_v1::{EmojiWay, KeyModifiers},
    state::Sash,
};

/// The version of sash_shell_v1 that has the picker.
pub const SHELL_VERSION: u32 = 25;
/// The picker's layer surface.
pub const NAMESPACE: &str = "emoji-picker";
/// A pick is at most this long (the longest emoji is 35 bytes).
pub const PICK_BYTES: usize = 64;

/// A key for the open picker.
#[derive(Clone)]
pub struct Key {
    pub code: u32,
    sym: Keysym,
    text: Option<char>,
    mods: KeyModifiers,
}

impl Key {
    pub fn new(code: u32, sym: Keysym, mods: &ModifiersState) -> Self {
        let plain = !mods.ctrl && !mods.alt && !mods.logo;
        let mut held = KeyModifiers::empty();
        held.set(KeyModifiers::Shift, mods.shift);
        held.set(KeyModifiers::Ctrl, mods.ctrl);
        held.set(KeyModifiers::Alt, mods.alt);
        Self {
            code,
            sym,
            text: sym.key_char().filter(|c| plain && !c.is_control()),
            mods: held,
        }
    }

    /// Held, it repeats: movement, deleting and text (as in sash-ui), never Enter, Tab or
    /// Escape.
    fn repeats(&self) -> bool {
        self.text.is_some()
            || matches!(
                self.sym,
                Keysym::Left
                    | Keysym::Right
                    | Keysym::Up
                    | Keysym::Down
                    | Keysym::Page_Up
                    | Keysym::Page_Down
                    | Keysym::BackSpace
                    | Keysym::Delete
            ) && !self.mods.contains(KeyModifiers::Alt)
    }
}

#[derive(Default)]
pub struct EmojiPicker {
    open: Option<EmojiWay>,
    /// The held key that repeats, and a number that outdates older timers.
    held: Option<Key>,
    generation: u64,
    /// The keyboards that were given keys of their own (typing a pick as a key).
    typed: HashMap<WlKeyboard, Slots>,
}

impl EmojiPicker {
    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// The keymap changed: every keyboard was just sent the new one.
    pub fn keymap_changed(&mut self) {
        self.typed.clear();
    }

    fn stop_repeat(&mut self) {
        self.held = None;
        self.generation += 1;
    }
}

/// The spare keys of one keyboard's keymap and the characters put on them, the most
/// recently typed last. Each new character takes the least recently typed one's place,
/// so an app that reads its keymap late (X11) still finds the last ones.
#[derive(Default)]
struct Slots(Vec<char>, Vec<(String, u32)>);

/// `keymap` (its text) with `chars` on the keys `spare`, by position.
fn with_chars(keymap: &str, spare: &[(String, u32)], chars: &[char]) -> Option<String> {
    let section = keymap.find("xkb_symbols")?;
    let end = section + keymap[section..].find("\n};")?;
    let mut keys = String::new();
    for ((name, _), c) in spare.iter().zip(chars) {
        keys.push_str(&format!(
            "\n\tkey <{name}> {{ [ U{:04X} ] }};",
            u32::from(*c)
        ));
    }
    Some(format!("{}{keys}{}", &keymap[..end], &keymap[end..]))
}

/// The keys `keymap` names but gives no symbol, that every app can be sent (X11 has
/// codes up to 255).
fn spare_keys(keymap: &str) -> Vec<(String, u32)> {
    let named = |line: &str| -> Option<String> {
        let start = line.find('<')? + 1;
        let len = line[start..].find('>')?;
        Some(line[start..start + len].to_owned())
    };
    let used: std::collections::HashSet<String> = keymap
        .lines()
        .filter(|l| l.trim_start().starts_with("key "))
        .filter_map(named)
        .collect();
    keymap
        .lines()
        .take_while(|l| !l.starts_with("xkb_types"))
        .filter(|l| l.trim_start().starts_with('<'))
        .filter_map(|l| {
            let code = l.split('=').nth(1)?.trim().trim_end_matches(';').parse();
            Some((named(l)?, code.ok()?))
        })
        .filter(|(name, code)| (9..=255).contains(code) && !used.contains(name))
        .collect()
}

impl Sash {
    /// mod+.: opens the picker, or closes it.
    pub fn toggle_emoji_picker(&mut self) {
        if self.emoji.is_open() {
            self.close_emoji_picker();
            return;
        }
        let Some(shell) = self.window_list.shells_since(SHELL_VERSION).next().cloned() else {
            tracing::debug!("no emoji picker: the shell is not running or too old");
            return;
        };
        if self.session_lock.active()
            || self.greeter_mode()
            || self.switcher.is_open()
            || self.workspace_switcher.is_held()
            || self.clipboard.drag.is_some()
            || self.seat.get_pointer().is_some_and(|p| p.is_grabbed())
        {
            return;
        }
        let Some((way, monitor, at)) = self.emoji_place() else {
            tracing::debug!("no emoji picker in a password field");
            return;
        };
        self.emoji.open = Some(way);
        shell.emoji_picker_show(monitor as u32 + 1, way, at.x, at.y, at.w, at.h);
    }

    /// How a pick would reach the app with the keyboard, and what the picker opens
    /// beside, with its monitor. None: a password is being typed.
    fn emoji_place(&self) -> Option<(EmojiWay, usize, Rect)> {
        let focus = self.seat.get_keyboard().and_then(|k| k.current_focus());
        if self.secure_input(focus.as_ref()) {
            return None;
        }
        let pointer = || {
            let at = self
                .seat
                .get_pointer()
                .map(|p| p.current_location())
                .unwrap_or_default();
            let m = self
                .windows
                .monitor_at(at.x, at.y)
                .unwrap_or_else(|| self.pointer_monitor());
            let at = at.to_i32_floor::<i32>() - Point::from(self.windows.monitor(m).origin);
            (m, Rect::new(at.x, at.y, 0, 0))
        };
        let middle = || {
            (
                EmojiWay::Copy,
                self.pointer_monitor(),
                Rect::new(0, 0, 0, 0),
            )
        };
        let Some(focus) = focus else {
            return Some(middle());
        };
        if let Some(field) = self.text_inputs.field() {
            if field.secret {
                return None;
            }
            let (m, at) = field
                .caret
                .and_then(|caret| self.caret_on_monitor(&focus, caret))
                .unwrap_or_else(pointer);
            return Some((EmojiWay::Text, m, at));
        }
        // It talks text-input and has no field, or it takes no keys at all.
        let types = !self.text_inputs.speaks()
            && focus.client().is_some_and(|c| {
                self.seat
                    .get_keyboard()
                    .is_some_and(|k| k.client_keyboards(&c).next().is_some())
            });
        if !types {
            return Some(middle());
        }
        let (m, at) = pointer();
        Some((EmojiWay::Keys, m, at))
    }

    /// A text cursor in `surface`'s coordinates, in its monitor's; None when the
    /// surface is not shown or the cursor is outside its monitor.
    fn caret_on_monitor(
        &self,
        surface: &smithay::reexports::wayland_server::protocol::wl_surface::WlSurface,
        caret: Rect,
    ) -> Option<(usize, Rect)> {
        let (m, origin) = self.shown_origin(surface)?;
        let offset: Point<i32, Logical> = self
            .windows
            .by_surface(surface)
            .map(|w| w.window.geometry().loc)
            .unwrap_or_default();
        let at = Rect::new(
            origin.x - offset.x + caret.x,
            origin.y - offset.y + caret.y,
            caret.w,
            caret.h,
        );
        let output = self.windows.monitor(m).layout.output();
        let inside = at.x >= output.x
            && at.y >= output.y
            && at.x <= output.x + output.w
            && at.y + at.h <= output.y + output.h;
        inside.then_some((m, at))
    }

    /// Ends the picker and tells the shell.
    pub fn close_emoji_picker(&mut self) {
        if self.emoji.open.take().is_none() {
            return;
        }
        self.emoji.stop_repeat();
        for shell in self.window_list.shells_since(SHELL_VERSION) {
            shell.emoji_picker_hide();
        }
    }

    /// The app changed what it says of its text field: the picker does not stay open
    /// over a password, and ends with the field it was opened for.
    pub fn emoji_field_changed(&mut self) {
        let field = self.text_inputs.field();
        let ends = match self.emoji.open {
            Some(EmojiWay::Text) => field.is_none_or(|f| f.secret),
            Some(_) => field.is_some_and(|f| f.secret),
            None => false,
        };
        if ends {
            self.close_emoji_picker();
        }
    }

    /// A key pressed while the picker is open.
    pub fn emoji_key(&mut self, key: Key) {
        self.emoji.stop_repeat();
        self.send_emoji_key(&key);
        let rate = self.settings.values.repeat_rate;
        if !key.repeats() || rate == 0 || !self.emoji.is_open() {
            return;
        }
        let every = Duration::from_millis(1000 / u64::from(rate));
        let first = Duration::from_millis(self.settings.values.repeat_delay.max(1).into());
        let generation = self.emoji.generation;
        self.emoji.held = Some(key);
        let _ = self
            .loop_handle
            .insert_source(Timer::from_duration(first), move |_, _, server| {
                let state = &mut server.state;
                if state.emoji.generation != generation {
                    return TimeoutAction::Drop;
                }
                let Some(key) = state.emoji.held.clone() else {
                    return TimeoutAction::Drop;
                };
                state.send_emoji_key(&key);
                TimeoutAction::ToDuration(every)
            });
    }

    fn send_emoji_key(&self, key: &Key) {
        if !self.emoji.is_open() {
            return;
        }
        for shell in self.window_list.shells_since(SHELL_VERSION) {
            shell.emoji_picker_key(
                key.sym.raw(),
                key.text.map(String::from).unwrap_or_default(),
                key.mods,
            );
        }
    }

    /// A key was let go: it repeats no more.
    pub fn emoji_key_released(&mut self, code: u32) {
        if self.emoji.held.as_ref().is_some_and(|k| k.code == code) {
            self.emoji.stop_repeat();
        }
    }

    /// Whether `location` is on the picker.
    pub fn on_emoji_picker(&self, location: Point<f64, Logical>) -> bool {
        self.emoji.is_open()
            && self.layer_above(location).is_some_and(|(id, _)| {
                self.layers
                    .entries
                    .iter()
                    .any(|e| e.id == id && e.namespace == NAMESPACE)
            })
    }

    /// sash_shell_v1.emoji_picker_pick.
    pub fn emoji_pick(&mut self, text: &str, keep_open: bool) {
        let fits =
            !text.is_empty() && text.len() <= PICK_BYTES && !text.chars().any(char::is_control);
        if fits && !self.session_lock.active() {
            match self.emoji.open {
                Some(EmojiWay::Text) => {
                    self.text_inputs.commit(text);
                }
                Some(EmojiWay::Keys) => self.type_as_keys(text),
                _ => {}
            }
        }
        if !keep_open {
            self.close_emoji_picker();
        }
    }

    /// Types `text` in the focused app, one key press per character, on keys its keymap
    /// has no symbol for. The user's own keys stay as they are.
    fn type_as_keys(&mut self, text: &str) {
        let Some(keyboard) = self.seat.get_keyboard() else {
            return;
        };
        let Some(client) = keyboard.current_focus().and_then(|f| f.client()) else {
            return;
        };
        let base = keyboard.with_xkb_state(self, |context| {
            let xkb = context.xkb().lock().unwrap_or_else(|e| e.into_inner());
            // SAFETY: the keymap is only read, and no reference to it outlives the lock.
            unsafe { xkb.keymap() }.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1)
        });
        let keyboards: Vec<WlKeyboard> = keyboard.client_keyboards(&client).collect();
        let mods = keyboard.modifier_state().serialized;
        let time = self.started.elapsed().as_millis() as u32;
        self.emoji.typed.retain(|k, _| k.is_alive());
        let chars: Vec<char> = text.chars().collect();
        for wl in keyboards {
            let slots = self.emoji.typed.entry(wl.clone()).or_default();
            if slots.1.is_empty() {
                slots.1 = spare_keys(&base);
            }
            if !slots.place(&chars) {
                let map = with_chars(&base, &slots.1, &slots.0).and_then(|map| {
                    xkb::Keymap::new_from_string(
                        &xkb::Context::new(xkb::CONTEXT_NO_FLAGS),
                        map,
                        xkb::KEYMAP_FORMAT_TEXT_V1,
                        xkb::KEYMAP_COMPILE_NO_FLAGS,
                    )
                });
                let sent = map.is_some_and(|map| KeymapFile::new(&map).send(&wl).is_ok());
                if !sent {
                    tracing::warn!("no keymap to type an emoji with");
                    self.emoji.typed.remove(&wl);
                    continue;
                }
            }
            let Some(slots) = self.emoji.typed.get(&wl) else {
                continue;
            };
            let serial = || u32::from(SERIAL_COUNTER.next_serial());
            // No modifier for the emoji (Shift+Enter picks too), then what is held.
            wl.modifiers(serial(), 0, 0, mods.locked, mods.layout_effective);
            for c in &chars {
                let Some(code) = slots.code(*c) else { continue };
                for state in [KeyState::Pressed, KeyState::Released] {
                    wl.key(serial(), time, code - 8, state.into());
                }
            }
            wl.modifiers(
                serial(),
                mods.depressed,
                mods.latched,
                mods.locked,
                mods.layout_effective,
            );
        }
    }

    /// The shell's own source with a copied emoji becomes the selection
    /// (sash_shell_v1.set_text_selection), only while the picker copies.
    pub fn emoji_copies(&self) -> bool {
        self.emoji.open == Some(EmojiWay::Copy) && !self.session_lock.active()
    }

    /// A shell went away (it is off the list already): the picker went with it.
    pub fn emoji_shell_gone(&mut self) {
        if self
            .window_list
            .shells_since(SHELL_VERSION)
            .next()
            .is_none()
        {
            self.close_emoji_picker();
        }
    }
}

impl Slots {
    /// Makes sure every one of `chars` has a key; true: they all had one already.
    fn place(&mut self, chars: &[char]) -> bool {
        let mut had = true;
        for c in chars {
            if self.0.contains(c) {
                continue;
            }
            had = false;
            if self.0.len() < self.1.len() {
                self.0.push(*c);
                continue;
            }
            // The first key none of this emoji's characters is on, the keys taken in turn.
            if let Some(i) = self.0.iter().position(|old| !chars.contains(old)) {
                // Its key goes last; the characters after it keep theirs.
                self.0.remove(i);
                self.1[i..].rotate_left(1);
                self.0.push(*c);
            }
        }
        had
    }

    fn code(&self, c: char) -> Option<u32> {
        let i = self.0.iter().position(|x| *x == c)?;
        self.1.get(i).map(|(_, code)| *code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slots(n: u32) -> Slots {
        Slots(
            Vec::new(),
            (0..n).map(|i| (format!("K{i}"), 90 + i)).collect(),
        )
    }

    /// Characters keep their key until theirs is the oldest.
    #[test]
    fn spare_keys_are_taken_in_turn() {
        let mut s = slots(3);
        assert!(!s.place(&['a', 'b', 'c']));
        let b = s.code('b');
        assert!(s.place(&['b']));
        assert!(!s.place(&['d']));
        assert_eq!(s.code('a'), None);
        assert_eq!((s.code('b'), s.code('d')), (b, Some(90)));
        assert!(!s.place(&['e']));
        assert_eq!(s.code('b'), None);
        assert_eq!(
            (s.code('c'), s.code('d'), s.code('e')),
            (Some(92), Some(90), b)
        );
        // More characters than keys: the ones that fit, and no panic.
        s.place(&['1', '2', '3', '4', '5']);
        assert_eq!(s.0.len(), 3);
    }

    /// Real keymaps have spare keys, and still compile with emoji on them.
    #[test]
    fn a_keymap_takes_emoji_on_its_spare_keys() {
        let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
        for layout in ["us", "dk", "de", "fr", "us,dk"] {
            let base = xkb::Keymap::new_from_names(
                &context,
                "",
                "",
                layout,
                "",
                None,
                xkb::KEYMAP_COMPILE_NO_FLAGS,
            )
            .expect("compiles");
            let text = base.get_as_string(xkb::KEYMAP_FORMAT_TEXT_V1);
            let spare = spare_keys(&text);
            // The longest emoji is a family of ten code points.
            assert!(spare.len() >= 10, "{layout}: {}", spare.len());
            let chars = ['🎉', '\u{200d}', '\u{fe0f}', 'é'];
            let map = with_chars(&text, &spare, &chars).expect("a symbols section");
            let map = xkb::Keymap::new_from_string(
                &context,
                map,
                xkb::KEYMAP_FORMAT_TEXT_V1,
                xkb::KEYMAP_COMPILE_NO_FLAGS,
            )
            .expect("compiles");
            let state = xkb::State::new(&map);
            for ((_, code), c) in spare.iter().zip(chars) {
                assert_eq!(
                    state.key_get_utf32((*code).into()),
                    u32::from(c),
                    "{layout}"
                );
            }
            // Every other key is as it was.
            let was = xkb::State::new(&base);
            for code in (9..=255u32).filter(|c| !spare.iter().any(|(_, s)| s == c)) {
                assert_eq!(
                    state.key_get_one_sym(code.into()),
                    was.key_get_one_sym(code.into())
                );
            }
        }
    }
}
