// SPDX-License-Identifier: Apache-2.0

//! Pictures of Sash's own apps as sash-wm shows them: its bar, buttons, outline and rounded
//! corners around each app's own drawing. The drawings are the apps' golden pictures
//! (made-up contents only; the apps' own tests check them), shown by a window that fills
//! its bar as they do, so sash-wm's tests need none of the apps. Every picture is looked at
//! before it is kept: `SASH_CAPTURE_DIR=<dir> cargo test -p sash-wm -- --ignored
//! gpu_capture_app_bars`.

use std::{
    path::Path,
    time::{Duration, Instant},
};

use sash_theme::{Appearance, Theme};
use sash_ui::{
    Canvas,
    app::{App, Ctl, Event, Runtime, SurfaceId, WindowSpec},
    window_bar::Place,
};

use super::{
    gpu::{frame_of, renderer, save_picture},
    harness::{
        Harness,
        keys::{ALT, F},
    },
};
use crate::{
    layout::{Rect, WindowId},
    trust::Role,
};

/// The room kept around the window.
const AROUND: i32 = 34;

/// An app's picture (its golden), and the name it is saved under.
const PICTURES: [(&str, &str, Appearance); 46] = {
    use Appearance::{Dark, Light};
    [
        ("calendar/tests/golden/week-dark", "calendar-dark", Dark),
        ("calendar/tests/golden/week-light", "calendar-light", Light),
        ("calendar/tests/golden/small-week", "calendar-narrow", Dark),
        ("calendar/tests/golden/which", "calendar-question", Dark),
        (
            "text-editor/tests/golden/editor-markdown-dark-x1",
            "text-editor-dark",
            Dark,
        ),
        (
            "text-editor/tests/golden/editor-markdown-light-x1",
            "text-editor-light",
            Light,
        ),
        (
            "text-editor/tests/golden/editor-small-640x400-dark-x1",
            "text-editor-narrow",
            Dark,
        ),
        (
            "text-editor/tests/golden/editor-unsaved-dark-x1",
            "text-editor-question",
            Dark,
        ),
        (
            "calculator/tests/golden/calculator-basic-dark-x1",
            "calculator-dark",
            Dark,
        ),
        (
            "calculator/tests/golden/calculator-basic-light-x1",
            "calculator-light",
            Light,
        ),
        (
            "calculator/tests/golden/calculator-small-300x400-dark-x1",
            "calculator-narrow",
            Dark,
        ),
        (
            "settings/tests/golden/settings-appearance-dark-x1",
            "settings-dark",
            Dark,
        ),
        (
            "settings/tests/golden/settings-appearance-light-x1",
            "settings-light",
            Light,
        ),
        (
            "settings/tests/golden/settings-collapsed-480x334-dark-x1",
            "settings-narrow",
            Dark,
        ),
        (
            "settings/tests/golden/settings-bluetooth-forget-dark-x1",
            "settings-question",
            Dark,
        ),
        ("gallery/tests/golden/library-dark-x1", "gallery-dark", Dark),
        (
            "gallery/tests/golden/library-light-x1",
            "gallery-light",
            Light,
        ),
        (
            "gallery/tests/golden/bar-small-library-dark",
            "gallery-narrow",
            Dark,
        ),
        (
            "software/tests/golden/software-discover-dark",
            "software-dark",
            Dark,
        ),
        (
            "software/tests/golden/software-discover-light",
            "software-light",
            Light,
        ),
        (
            "software/tests/golden/software-narrow-dark",
            "software-narrow",
            Dark,
        ),
        (
            "software/tests/golden/software-remove-dark",
            "software-question",
            Dark,
        ),
        (
            "system-monitor/tests/golden/monitor-processes-dark-x1",
            "system-monitor-dark",
            Dark,
        ),
        (
            "system-monitor/tests/golden/monitor-processes-light-x1",
            "system-monitor-light",
            Light,
        ),
        (
            "system-monitor/tests/golden/monitor-small-640x400-dark-x1",
            "system-monitor-narrow",
            Dark,
        ),
        ("files/tests/golden/files-grid-dark-x1", "files-dark", Dark),
        (
            "files/tests/golden/files-grid-light-x1",
            "files-light",
            Light,
        ),
        (
            "files/tests/golden/files-bar-506x340-dark-x1",
            "files-narrow",
            Dark,
        ),
        (
            "files/tests/golden/files-list-dark-x1",
            "files-list-dark",
            Dark,
        ),
        (
            "files/tests/golden/files-list-light-x1",
            "files-list-light",
            Light,
        ),
        (
            "files/tests/golden/files-tabs-dark-x1",
            "files-tabs-dark",
            Dark,
        ),
        (
            "files/tests/golden/files-tabs-light-x1",
            "files-tabs-light",
            Light,
        ),
        (
            "files/tests/golden/files-grid-dark-x1",
            "files-menu-dark",
            Dark,
        ),
        (
            "files/tests/golden/files-grid-light-x1",
            "files-menu-light",
            Light,
        ),
        (
            "files/tests/golden/files-properties-one-dark-x1",
            "files-properties-dark",
            Dark,
        ),
        (
            "files/tests/golden/files-properties-one-light-x1",
            "files-properties-light",
            Light,
        ),
        (
            "files/tests/golden/files-ask-compress-dark-x1",
            "files-compress-dark",
            Dark,
        ),
        (
            "files/tests/golden/files-ask-compress-dark-x1",
            "files-compress-kinds-dark",
            Dark,
        ),
        (
            "files/tests/golden/files-ask-lock-dark-x1",
            "files-compress-lock-dark",
            Dark,
        ),
        (
            "files/tests/golden/files-ask-pill-dark-x1",
            "files-extracting-dark",
            Dark,
        ),
        (
            "files/tests/golden/files-archives-dark-x1",
            "files-archive-menu-dark",
            Dark,
        ),
        (
            "files/tests/golden/files-ask-compress-light-x1",
            "files-compress-light",
            Light,
        ),
        (
            "files/tests/golden/files-ask-compress-light-x1",
            "files-compress-kinds-light",
            Light,
        ),
        (
            "files/tests/golden/files-ask-lock-light-x1",
            "files-compress-lock-light",
            Light,
        ),
        (
            "files/tests/golden/files-ask-pill-light-x1",
            "files-extracting-light",
            Light,
        ),
        (
            "files/tests/golden/files-archives-light-x1",
            "files-archive-menu-light",
            Light,
        ),
    ]
};

/// What lies over a window (a popup of its own there): the picture it is over, its golden
/// and its place.
const OVER: [(&str, &str, (i32, i32)); 6] = [
    (
        "files-menu-dark",
        "files/tests/golden/files-menu-file-dark-x1",
        (610, 250),
    ),
    (
        "files-menu-light",
        "files/tests/golden/files-menu-file-light-x1",
        (610, 250),
    ),
    (
        "files-compress-kinds-dark",
        "files/tests/golden/files-menu-kinds-dark-x1",
        (384, 163),
    ),
    (
        "files-archive-menu-dark",
        "files/tests/golden/files-menu-archive-dark-x1",
        (500, 200),
    ),
    (
        "files-compress-kinds-light",
        "files/tests/golden/files-menu-kinds-light-x1",
        (384, 163),
    ),
    (
        "files-archive-menu-light",
        "files/tests/golden/files-menu-archive-light-x1",
        (500, 200),
    ),
];

/// A window that shows a picture (premultiplied RGBA) and fills its bar with it.
struct Shown {
    fills_bar: bool,
    over: Option<(Box<Shown>, (i32, i32))>,
    picture: Vec<u8>,
    size: (u32, u32),
    configured: (u32, u32),
    place: Place,
}

impl Shown {
    /// `name`'s picture, with what lies over it.
    fn of(crates: &Path, golden: &str, name: &str) -> Self {
        let path = |golden: &str| crates.join(format!("sash-{golden}.png"));
        let mut shown = Self::read(&path(golden));
        // Properties has the ordinary bar.
        shown.fills_bar = !name.contains("properties");
        shown.over = OVER.iter().find(|o| o.0 == name).map(|(_, over, at)| {
            let over = Self::read(&path(over));
            (Box::new(over), *at)
        });
        shown
    }

    fn read(path: &Path) -> Self {
        let file = std::fs::File::open(path).expect("the app's golden");
        let decoder = png::Decoder::new(std::io::BufReader::new(file));
        let mut reader = decoder.read_info().expect("png");
        let mut picture = vec![0; reader.output_buffer_size().expect("png size")];
        let info = reader.next_frame(&mut picture).expect("png frame");
        Self {
            fills_bar: true,
            over: None,
            picture,
            size: (info.width, info.height),
            configured: (0, 0),
            place: Place::default(),
        }
    }

    /// Glass, under the bar, is laid over the bar's own tone: there is no wallpaper here.
    fn over_chrome(&mut self, appearance: Appearance) {
        let c = Theme::of(appearance.mode()).chrome.rgb.to_be_bytes();
        let under = self.size.0 as usize * 34 * 4;
        for px in self.picture[under..].as_chunks_mut::<4>().0 {
            let rest = 255 - u32::from(px[3]);
            for (v, below) in px.iter_mut().zip([c[1], c[2], c[3], 255]) {
                *v = (u32::from(*v) + u32::from(below) * rest / 255).min(255) as u8;
            }
        }
    }

    fn start(&mut self, ctl: &mut Ctl) {
        ctl.create_window(WindowSpec {
            title: "Picture".into(),
            app_id: "picture".into(),
            size: self.size,
            min_size: (233, 144),
            fills_bar: self.fills_bar,
        });
    }
}

impl App for Shown {
    fn draw(&mut self, _: SurfaceId, canvas: &mut Canvas) {
        canvas.clear();
        let (w, h) = self.size;
        canvas.pixels(&self.picture, w, h, 0, 0);
        if let Some((over, (x, y))) = &self.over {
            let (w, h) = over.size;
            canvas.pixels_rounded(&over.picture, w, h, *x, *y, 0.0);
        }
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { surface, size, .. } => {
                self.configured = size;
                if self.fills_bar {
                    ctl.set_bar_items(surface, Vec::new());
                }
                ctl.damage_all(surface);
            }
            Event::WindowLook { look, .. } => self.place = Place::of(&look),
            _ => {}
        }
    }
}

#[test]
#[ignore = "needs a GPU"]
fn gpu_capture_app_bars() {
    let crates = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("the workspace");
    let mut gpu = renderer();
    for (golden, name, appearance) in PICTURES {
        let mut shown = Shown::of(crates, golden, name);
        shown.over_chrome(appearance);
        // The outline is outside what the app draws.
        let bar = if shown.fills_bar { 0 } else { 34 };
        let (w, h) = (shown.size.0 as i32 + 2, shown.size.1 as i32 + 2 + bar);
        let screen = (w + 2 * AROUND, h + 2 * AROUND);
        let mut harness = Harness::new();
        harness.timeout = Duration::from_secs(60);
        let state = &mut harness.server.state;
        state.set_layout_area(screen.into());
        let layout = &mut state.windows.layout;
        layout.set_radius(crate::layout::shape::RADIUS);
        state.settings.values.appearance = appearance;
        state.appearance = appearance;
        let ours = state.privileged_connection_for_tests_as(Role::Calendar);
        harness.run_with_remote(move |server| {
            let want = shown.size;
            let fills = shown.fills_bar;
            let mut rt = Runtime::connect(ours, shown, |a, ctl| a.start(ctl)).expect("the app");
            let mut pump = |what: &str, done: &dyn Fn(&Shown) -> bool| {
                let deadline = Instant::now() + super::harness::WAIT;
                while !done(rt.app()) {
                    assert!(Instant::now() < deadline, "{name}: {what}");
                    rt.dispatch(Some(Duration::from_millis(5))).expect("app");
                }
                for _ in 0..10 {
                    rt.dispatch(Some(Duration::from_millis(5))).expect("app");
                }
            };
            pump("the tile", &|a| {
                a.configured != (0, 0) && (!fills || a.place.buttons == Some(0))
            });
            server.on_server(move |h_| {
                h_.chord(&[ALT, F]);
                let state = &mut h_.server.state;
                let rect = Rect::new(AROUND, AROUND, w, h);
                state.windows.layout.set_floating_rect(WindowId(1), rect);
                state.arrange();
            });
            pump("floating", &|a| {
                (!fills || a.place.buttons == Some(102)) && a.configured == want
            });
            std::mem::forget(rt);
        });
        for _ in 0..10 {
            harness.step();
        }
        let (fw, fh, pixels) = frame_of(&mut gpu, &harness.server.state, screen, 1.0);
        save_picture(&format!("{name}.png"), (fw as u32, fh as u32), &pixels);
    }
}
