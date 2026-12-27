// SPDX-License-Identifier: Apache-2.0

//! A switch's knob seen on its way (docs/design.md, "SWITCH"), in any window: `frame`
//! shows the page, the test changes the switch as its app does, `slides` looks.

#![allow(dead_code)]

use std::time::Duration;

use sash_ui::{Canvas, NodeId, Rect, Text, Ui, View, tree::Kind};

/// The switch `name` (an app's name in it or not) and whether it is on.
pub fn switch(ui: &Ui, name: &Text) -> Option<(NodeId, bool)> {
    let tree = ui.tree();
    tree.order().into_iter().find_map(|id| {
        let node = tree.get(id)?;
        match (&node.kind, node.name()) {
            (Kind::Toggle(t), Some(n)) if n.shaped() == name.shaped() => Some((id, t.on)),
            _ => None,
        }
    })
}

/// A frame at `t` milliseconds, as a window makes one.
pub fn frame(ui: &mut Ui, t: u64) {
    View::frame(ui, Duration::from_millis(t));
    let (w, h) = ui.logical_size();
    let (w, h) = (w.max(1) as u32, h.max(1) as u32);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let full = Rect::sized(w as i32, h as i32);
    ui.draw(&mut Canvas::new(&mut pixels, w, h, full).expect("canvas"));
}

/// Whether the switch, just turned, is seen between its ends, its first frame at `t`.
pub fn slides(ui: &mut Ui, name: impl Into<Text>, t: u64) -> bool {
    let name = name.into();
    let at = |ui: &Ui| {
        let (id, on) = switch(ui, &name).expect("the switch");
        (ui.drawn_knob(id, on), f32::from(on))
    };
    frame(ui, t);
    let (first, end) = at(ui);
    frame(ui, t + 40);
    let (part, _) = at(ui);
    frame(ui, t + 400);
    assert_eq!(at(ui).0, end, "at its end");
    first == 1.0 - end && part > 0.0 && part < 1.0
}
