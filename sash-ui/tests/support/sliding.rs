// SPDX-License-Identifier: Apache-2.0

//! A switch's knob seen on its way (docs/design.md, "SWITCH"), in any window: `frame`
//! shows the page, the test changes the switch as its app does, `slides` looks.

#![allow(dead_code)]

use std::{
    sync::atomic::{AtomicU64, Ordering},
    time::Duration,
};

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

/// Two frames a second apart, later than any before: what was on its way is there, for a
/// picture of the page at rest.
pub fn settle(ui: &mut Ui) {
    static LATER: AtomicU64 = AtomicU64::new(1_000_000);
    let t = LATER.fetch_add(2000, Ordering::Relaxed);
    View::frame(ui, Duration::from_millis(t));
    View::frame(ui, Duration::from_millis(t + 1000));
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

/// A frame at `t` milliseconds, then where the segment `name` of a segmented control
/// begins and where the control's fill does, from the control's corner (across and down
/// together: one of them moves).
pub fn segment(ui: &mut Ui, name: &str, t: u64) -> (f32, f32) {
    frame(ui, t);
    let tree = ui.tree();
    let named = |id: &NodeId| {
        let name = Text::from(name.to_owned());
        ui.drawn_ink(*id).is_some() && tree.get(*id).and_then(|n| n.name()) == Some(&name)
    };
    let id = tree.order().into_iter().find(named).expect("the segment");
    let segment = tree.get(id).expect("in the tree");
    let group = segment.parent().expect("its control");
    let (r, g) = (segment.rect(), tree.get(group).expect("drawn").rect());
    let fill = ui.drawn_fill(group).expect("a choice");
    ((r.x - g.x + r.y - g.y) as f32, fill.0 + fill.1)
}
