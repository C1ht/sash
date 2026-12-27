// SPDX-License-Identifier: Apache-2.0

//! Every switch of a page slides (docs/design.md, "SWITCH"): pressed the way the window
//! presses it, sash-wm's answer building the page again before anything is drawn, and
//! changed from elsewhere while the page is shown.

use std::time::Duration;

use sash_settings::app::SettingsApp;
use sash_ui::{Input, Key, NodeId, Text, View, tree::Kind};

#[path = "../../../sash-ui/tests/support/sliding.rs"]
pub mod sliding;

use sliding::{frame, slides, switch};

/// A switch: its name, whether it is on.
type Found = (NodeId, Text, bool);

fn found(app: &SettingsApp) -> Vec<Found> {
    let tree = app.ui.tree();
    tree.order()
        .into_iter()
        .filter_map(|id| {
            let node = tree.get(id)?;
            let Kind::Toggle(t) = &node.kind else {
                return None;
            };
            (!tree.is_disabled(id)).then(|| (id, node.name().unwrap().clone(), t.on))
        })
        .collect()
}

/// What became of a page's switches when each was pressed.
#[derive(Debug, Default)]
pub struct Walked {
    pub slid: Vec<String>,
    /// They change only when the system answers.
    pub waiting: Vec<String>,
    pub jumped: Vec<String>,
}

/// Presses each switch of the page `make` shows.
pub fn walk(make: &dyn Fn() -> SettingsApp, into: &mut Walked) {
    let shown = |n: &Text| match n {
        Text::Own(s) => s.to_string(),
        Text::Client(_) => "(an app's)".into(),
    };
    let Walked {
        slid,
        waiting,
        jumped,
    } = into;
    let mut i = 0;
    loop {
        let mut app = make();
        app.set_size(sash_settings::app::WINDOW);
        frame(&mut app.ui, 1000);
        let all = found(&app);
        for (id, name, on) in &all {
            assert_eq!(
                app.ui.drawn_knob(*id, *on),
                f32::from(*on),
                "{name:?} rests"
            );
        }
        let Some((id, name, was)) = all.get(i).cloned() else {
            break;
        };
        i += 1;
        let before = app.values.clone();
        app.ui.set_focus(Some(id));
        // Below the page's edge, it is scrolled to and seen first.
        frame(&mut app.ui, 2000);
        frame(&mut app.ui, 2400);
        View::input(&mut app.ui, Input::Key(Key::Enter), Duration::from_secs(5));
        let out = app.react();
        let sent: Vec<(&str, &str)> = out.settings.iter().map(|(k, v)| (*k, &**v)).collect();
        app.settings_arrived_for_tests(&sent);
        match switch(&app.ui, &name) {
            Some((_, on)) if on != was => {}
            _ => {
                waiting.push(shown(&name));
                continue;
            }
        }
        if !slides(&mut app.ui, name.clone(), 5004) {
            jumped.push(format!("{} (pressed)", shown(&name)));
        }
        // The other way, from elsewhere, long after the last frame.
        let back: Vec<(&str, &str)> = sent
            .iter()
            .filter_map(|(k, _)| Some((*k, before.get(*k)?.as_str())))
            .collect();
        if !back.is_empty() && back.len() == sent.len() {
            app.settings_arrived_for_tests(&back);
            assert_eq!(switch(&app.ui, &name).unwrap().1, was);
            if !slides(&mut app.ui, name.clone(), 60_000) {
                jumped.push(format!("{} (from elsewhere)", shown(&name)));
            }
        }
        slid.push(shown(&name));
    }
}
