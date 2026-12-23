// SPDX-License-Identifier: Apache-2.0

//! The shell's side of the emoji picker (owner, 2026-12-22; crate::emoji): sash-wm says
//! when it opens, beside what, and passes the keys on; a pick goes back to it, or is
//! copied here when there is nothing to type in. The list is made when the picker
//! opens and dropped when it closes. Nothing typed or picked is logged.

use std::{sync::Arc, time::Duration};

use sash_text::TextStack;
use sash_ui::{
    Canvas, Edges, Input, Keyboard, Layer, Modifiers, PanelSpec, Rect, Symbol, TextStyle,
    app::{Ctl, EmojiWay, SurfaceId},
};

use super::{LockPhase, Shell};
use crate::{
    emoji::{
        Language, List,
        store::{self, Store},
        view::{self, Picker, PickerEvent},
    },
    notifications::{Note, NoteIcon},
};

pub(super) const LABEL_TIMER: u64 = 0x454D_4C42;
pub(super) const HOLD_TIMER: u64 = 0x454D_484F;
/// The choice has rested this long: its name shows.
const LABEL_WAIT: Duration = Duration::from_millis(500);
/// A press held this long: the skin tones.
const HOLD_WAIT: Duration = Duration::from_millis(400);
/// Between the text cursor (or the pointer) and the picker, and to the screen's edge.
const GAP: i32 = 8;
const EDGE: i32 = 13;
/// The copied emoji's picture in the notice.
const PICTURE: u32 = 89;

pub(super) struct Open {
    pub(super) surface: SurfaceId,
    pub(super) picker: Picker,
    way: EmojiWay,
    label_at: Option<Duration>,
    hold_at: Option<Duration>,
}

/// Where the picker goes on an output of `size`: under what it opens beside, over it
/// when there is no room below, its text lined up with the cursor.
fn place(at: Rect, size: (u32, u32)) -> (i32, i32) {
    let (w, h) = (view::SIZE.0 as i32, view::SIZE.1 as i32);
    let (sw, sh) = (size.0 as i32, size.1 as i32);
    let within = |v: i32, most: i32| v.min(most - EDGE).max(EDGE);
    let below = at.bottom() + GAP;
    let above = at.y - GAP - h;
    let y = if below + h <= sh - EDGE || above < EDGE {
        below
    } else {
        above
    };
    (within(at.x - EDGE, sw - w), within(y, sh - h))
}

/// `emoji` drawn PICTURE wide, premultiplied RGBA.
fn picture(emoji: &str) -> Option<Vec<u8>> {
    let mut text = TextStack::new();
    let style = TextStyle::new(PICTURE as f32 * 0.8, 400).dm_sans().text();
    let line = text.line(&emoji.into(), style, None);
    let image = text.draw(&line, 1.0, [255; 4]);
    let mut pixels = vec![0; (PICTURE * PICTURE * 4) as usize];
    let side = PICTURE as i32;
    let mut canvas = Canvas::new(&mut pixels, PICTURE, PICTURE, Rect::new(0, 0, side, side))?;
    let at = |room: f32| ((PICTURE as f32 - room) / 2.0).round() as i32;
    canvas.text(&image, at(line.width()), at(line.height()));
    Some(pixels)
}

impl Shell {
    pub fn emoji_surface(&self) -> Option<SurfaceId> {
        self.emoji.as_ref().map(|o| o.surface)
    }

    /// The open picker (tests).
    pub fn emoji_picker(&self) -> Option<&Picker> {
        self.emoji.as_ref().map(|o| &o.picker)
    }

    pub(super) fn emoji_show(&mut self, display: u32, way: EmojiWay, at: Rect, ctl: &mut Ctl) {
        self.emoji_hide(ctl);
        if self.lock.phase != LockPhase::Unlocked {
            ctl.emoji_close();
            return;
        }
        let output = self.outputs.iter().find(|o| o.number == display);
        let size = output
            .filter(|o| !o.primary)
            .and_then(|o| self.output_sizes.get(&o.id))
            .copied()
            .unwrap_or(self.wallpaper_size);
        let mut spec = PanelSpec {
            layer: Layer::Overlay,
            anchor: Edges::default(),
            size: view::SIZE,
            exclusive_zone: -1,
            margin: 0,
            margins: None,
            namespace: "emoji-picker".into(),
            keyboard: Keyboard::None,
            output: output.map(|o| o.id),
        };
        // Nothing to type in: the middle of the screen.
        if way != EmojiWay::Copy {
            let (x, y) = place(at, size);
            spec.anchor.top = true;
            spec.anchor.left = true;
            spec.margins = Some([y, 0, 0, x]);
        }
        let store = self
            .state_dir
            .as_ref()
            .map(|d| {
                // A pick still being written is newer than the file.
                let path = d.join(store::FILE);
                match self.saver.waiting(&path) {
                    Some(text) => Store::parse(&text),
                    None => Store::load(&path),
                }
            })
            .unwrap_or_default();
        let mut text = TextStack::new();
        let list = List::new(|e| text.has_emoji(e));
        let picker = Picker::new(
            self.theme,
            self.glass(),
            self.loader.clone(),
            list,
            store,
            Language::of_session(),
        );
        let surface = ctl.create_layer(spec);
        self.blur(Some(surface), view::SIZE, view::RADIUS as u32, ctl);
        self.emoji = Some(Open {
            surface,
            picker,
            way,
            label_at: None,
            hold_at: None,
        });
        self.emoji_after(ctl);
    }

    pub(super) fn emoji_hide(&mut self, ctl: &mut Ctl) {
        if let Some(open) = self.emoji.take() {
            self.blurred.remove(&open.surface);
            ctl.destroy(open.surface);
        }
    }

    pub(super) fn emoji_configured(&mut self, size: (u32, u32), ctl: &mut Ctl) {
        if let Some(open) = &mut self.emoji {
            open.picker.configure(size);
            ctl.damage_all(open.surface);
        }
    }

    /// A key from the compositor, or the pointer on the picker.
    pub(super) fn emoji_input(&mut self, input: Input, modifiers: Modifiers, ctl: &mut Ctl) {
        if let Some(open) = &mut self.emoji {
            open.picker.input(input, modifiers, ctl.now());
            self.emoji_after(ctl);
        }
    }

    /// The compositor closed the surface (its output went away).
    pub(super) fn emoji_closed(&mut self, ctl: &mut Ctl) {
        self.emoji_hide(ctl);
        ctl.emoji_close();
    }

    pub(super) fn emoji_timer(&mut self, ctl: &mut Ctl) {
        let now = ctl.now();
        let Some(open) = &mut self.emoji else {
            return;
        };
        if open.label_at.take_if(|at| *at <= now).is_some() {
            open.picker.show_label();
        }
        if open.hold_at.take_if(|at| *at <= now).is_some() {
            open.picker.hold_over(now);
        }
        self.emoji_after(ctl);
    }

    pub(super) fn restyle_emoji(&mut self, ctl: &mut Ctl) {
        let glass = self.glass();
        if let Some(open) = &mut self.emoji {
            open.picker.ui.set_theme(self.theme);
            open.picker.ui.set_glass(glass);
            let surface = open.surface;
            ctl.damage_all(surface);
            self.blur(Some(surface), view::SIZE, view::RADIUS as u32, ctl);
        }
    }

    /// What the picker changed and asked for.
    fn emoji_after(&mut self, ctl: &mut Ctl) {
        let Some(open) = &mut self.emoji else {
            return;
        };
        let now = ctl.now();
        let (rest, hold) = open.picker.take_waits();
        if rest {
            open.label_at = Some(now + LABEL_WAIT);
            ctl.timer(LABEL_TIMER, LABEL_WAIT);
        }
        if hold {
            open.hold_at = Some(now + HOLD_WAIT);
            ctl.timer(HOLD_TIMER, HOLD_WAIT);
        }
        for rect in open.picker.ui.take_damage().rects() {
            ctl.damage(open.surface, *rect);
        }
        for event in open.picker.take_events() {
            match event {
                PickerEvent::Close => ctl.emoji_close(),
                PickerEvent::Pick { entry, tone, keep } => {
                    self.emoji_picked(entry, tone, keep, ctl)
                }
            }
        }
    }

    fn emoji_picked(&mut self, entry: usize, tone: usize, keep: bool, ctl: &mut Ctl) {
        let Some(open) = &mut self.emoji else {
            return;
        };
        let e = open.picker.list().entries[entry];
        let (text, way) = (e.toned(tone), open.way);
        let name = e.name(open.picker.language());
        let store = open.picker.store();
        store.picked(e.text, sash_ui::clock::epoch_now());
        if let Some(dir) = &self.state_dir {
            self.saver.save(dir.join(store::FILE), store.text());
        }
        if way != EmojiWay::Copy {
            ctl.emoji_pick(text, keep);
            return;
        }
        ctl.set_text_clipboard(text);
        if !keep {
            ctl.emoji_close();
        }
        let id = self.next_own_note();
        let icon = picture(text).map_or(NoteIcon::None, |rgba| NoteIcon::Image {
            width: PICTURE,
            height: PICTURE,
            rgba: Arc::from(rgba),
        });
        let summary = format!("{name} copied");
        let body = "Ctrl+V puts it where you want it";
        let note = Note {
            icon,
            transient: true,
            suppress_sound: true,
            ..Note::own(
                id,
                "Emoji",
                summary.as_str().into(),
                body,
                Symbol::MoodSmile,
            )
        };
        let now = self.epoch.elapsed();
        self.center.add(note, now);
        self.apply_center(ctl);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn under_the_cursor_or_over_it() {
        let screen = (1920, 1080);
        // The mockup: 8 under the line, 13 left of the cursor.
        assert_eq!(place(Rect::new(500, 300, 1, 21), screen), (487, 329));
        // No room below: 8 over it.
        assert_eq!(place(Rect::new(500, 900, 1, 21), screen), (487, 488));
        // Never nearer than 13 to an edge.
        assert_eq!(place(Rect::new(0, 0, 0, 0), screen), (13, 13));
        assert_eq!(place(Rect::new(1919, 500, 1, 21), screen), (1530, 529));
        // Room on neither side: as low as it goes, never off the top.
        assert_eq!(place(Rect::new(300, 300, 1, 21), (800, 600)), (287, 183));
        assert_eq!(place(Rect::new(9, 9, 1, 1), (300, 200)), (13, 13));
    }
}
