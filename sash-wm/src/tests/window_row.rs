// SPDX-License-Identifier: Apache-2.0

//! The window bar with the real sash-ui and the real shell (docs/design.md, "WINDOW BAR"):
//! an app fills its bar through `sash_ui::window_bar`, its things get their presses and the
//! rest of the bar moves the window; the shell shows the window menu and its rows work.
//! Pictures of both with a GPU: `SASH_CAPTURE_DIR=<dir> cargo test -p sash-wm -- --ignored
//! gpu_capture_window_bar`.

use std::{
    cell::RefCell,
    rc::Rc,
    time::{Duration, Instant},
};

use sash_shell::{
    apps::Apps,
    menu::{Action, window::WindowAct},
    shell::Shell,
};
use sash_ui::{
    Canvas, IconLoader, Input, Node, Pointer, Size, Surface, Symbol, Ui,
    app::{App, Ctl, Event, Runtime, SurfaceId, WindowSpec},
    controls::Icons,
    tree::Paint,
    window_bar::{self, Bar, Button, Choice, Place, Thing},
};
use smithay::backend::input::ButtonState;

use super::{
    decorations::{FLOAT, decorated, floating},
    gpu::renderer,
    harness::{
        Harness, Remote,
        keys::{ALT, C, DOWN, ENTER, ESC, W},
    },
    shell_app::{menu_rows, pump, tap},
};
use crate::{
    layout::{Rect, WindowId},
    seat::{BTN_LEFT, BTN_RIGHT},
    trust::Role,
};

/// A window with a bar as Calendar's, and what was pressed in it.
struct Filled {
    ui: Ui,
    icons: Icons,
    theme: sash_ui::Theme,
    size: (u32, u32),
    place: Place,
    surface: Option<SurfaceId>,
    targets: Vec<(sash_ui::NodeId, &'static str)>,
    pressed: Vec<&'static str>,
}

impl Filled {
    fn new(theme: sash_ui::Theme) -> Self {
        let icons = IconLoader::new(vec!["/nonexistent".into()], Vec::new(), "hicolor", false);
        Self {
            ui: Ui::new(Node::column(), theme, Surface::Chrome),
            icons: Rc::new(RefCell::new(icons)),
            theme,
            size: (400, 300),
            place: Place::default(),
            surface: None,
            targets: Vec::new(),
            pressed: Vec::new(),
        }
    }

    fn start(&mut self, ctl: &mut Ctl) {
        self.surface = Some(ctl.create_window(WindowSpec {
            title: "Filled".into(),
            app_id: "filled".into(),
            size: self.size,
            min_size: (233, 144),
            fills_bar: true,
        }));
    }

    fn build(&mut self, ctl: &mut Ctl) {
        let Some(surface) = self.surface else { return };
        self.ui = Ui::new(Node::column(), self.theme, Surface::Chrome);
        self.ui.resize(self.size.0 as i32, self.size.1 as i32);
        self.ui.set_clear_top(self.place.clear_top());
        let bar = Bar {
            from: 0,
            left: vec![Thing::Button(Button::glyph(Symbol::Plus, "New", "new"))],
            middle: Some(Thing::Choice(Choice {
                name: "View".into(),
                options: vec![("Day".into(), "day"), ("Week".into(), "week")],
                chosen: Some(1),
                open: "views",
                is_open: false,
                always_one: false,
            })),
            right: vec![Thing::Button(Button::glyph(
                Symbol::Search,
                "Search",
                "search",
            ))],
            menu: "menu",
            has_menu: true,
            menu_open: false,
        };
        let root = self.ui.root();
        let built = window_bar::add(&mut self.ui, root, &self.icons, &bar, self.place);
        let page = Node::column().width(Size::Flex(1)).height(Size::Flex(1));
        self.ui
            .add(root, page.fill(Paint::Surface(Surface::Page)).radius(0.0));
        let items = built.items(&self.ui, self.place, false);
        self.targets = built.controls;
        ctl.set_bar_items(surface, items);
        ctl.damage_all(surface);
    }
}

impl App for Filled {
    fn draw(&mut self, _: SurfaceId, canvas: &mut Canvas) {
        canvas.clear();
        self.ui.draw(canvas);
    }

    fn event(&mut self, event: Event, ctl: &mut Ctl) {
        match event {
            Event::Configured { size, .. } => {
                self.size = size;
                self.build(ctl);
            }
            Event::WindowLook { look, .. } => {
                self.place = Place::of(&look);
                self.build(ctl);
            }
            Event::Input {
                input: Input::Pointer(Pointer::Press { x, y }),
                ..
            } => {
                let hit = self.ui.hit(x, y);
                let on = self.targets.iter().find(|(n, _)| Some(*n) == hit);
                self.pressed.push(on.map_or("nothing", |(_, t)| t));
            }
            _ => {}
        }
    }
}

fn wait<A: App>(rt: &mut Runtime<A>, what: &str, done: impl Fn(&A) -> bool) {
    let deadline = Instant::now() + super::harness::WAIT;
    while !done(rt.app()) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        rt.dispatch(Some(Duration::from_millis(5))).expect("app");
    }
    // What it answered is with the server too.
    for _ in 0..10 {
        rt.dispatch(Some(Duration::from_millis(5))).expect("app");
    }
}

fn click(server: &Remote, (x, y): (i32, i32), button: u32) {
    server.on_server(move |h| {
        h.pointer_to(f64::from(x), f64::from(y));
        h.button(button, ButtonState::Pressed);
        h.button(button, ButtonState::Released);
    });
}

fn rect(server: &Remote, id: u64) -> Rect {
    let (tx, rx) = std::sync::mpsc::channel();
    server.on_server(move |h| {
        let layout = &h.server.state.windows.layout;
        let mut all = layout.floating_rects().into_iter();
        tx.send(all.find(|(w, _)| w.0 == id).map(|(_, r)| r))
            .unwrap();
    });
    rx.recv().unwrap().expect("a floating window")
}

#[test]
fn an_app_of_sash_ui_fills_its_bar() {
    let mut harness = Harness::new();
    let state = &mut harness.server.state;
    let stream = state.privileged_connection_for_tests_as(Role::Calendar);
    harness.run_with_remote(move |server| {
        let app = Filled::new(sash_ui::Theme::dark());
        let mut rt = Runtime::connect(stream, app, |a, ctl| a.start(ctl)).expect("the app");
        // In a tile: the row from the edge, with no buttons, over the whole tile.
        wait(&mut rt, "the tile", |a| {
            a.place.buttons == Some(0) && a.size == (798, 598)
        });
        click(&server, (1 + 5 + 14, 18), BTN_LEFT);
        wait(&mut rt, "New", |a| a.pressed == ["new"]);
        // Floating: the buttons, and New after them.
        floating(&server, 1);
        wait(&mut rt, "the buttons", |a| {
            a.place.buttons == Some(102) && a.size == (398, 298)
        });
        let at = |x: i32| (FLOAT.x + 1 + x, FLOAT.y + 1 + 17);
        click(&server, at(113 + 14), BTN_LEFT);
        wait(&mut rt, "New again", |a| a.pressed == ["new", "new"]);
        click(&server, at(398 - 5 - 14), BTN_LEFT);
        wait(&mut rt, "the menu", |a| a.pressed.last() == Some(&"menu"));
        // Between the views and the menu: the window moves, and the app hears nothing.
        let (x, y) = at(310);
        server.on_server(move |h| {
            h.pointer_to(f64::from(x), f64::from(y));
            h.button(BTN_LEFT, ButtonState::Pressed);
            h.pointer_to(f64::from(x + 40), f64::from(y + 30));
            h.button(BTN_LEFT, ButtonState::Released);
        });
        wait(&mut rt, "nothing", |_| true);
        assert_eq!(rt.app().pressed.len(), 3);
        let moved = rect(&server, 1);
        assert_eq!((moved.x, moved.y), (FLOAT.x + 40, FLOAT.y + 30));
    });
}

/// Moves the window menu's focus to the row doing `what` with Down, then Enter.
fn choose(rt: &mut Runtime<Shell>, server: &Remote, action: &Action) {
    let focused = |rt: &Runtime<Shell>| rt.app().menu.as_ref().and_then(|m| m.ui.focused());
    let target = rt.app().menu.as_ref().and_then(|m| m.node_of(action));
    assert!(target.is_some(), "the row is in the menu");
    for _ in 0..13 {
        let before = focused(rt);
        if before == target {
            return tap(server, ENTER);
        }
        tap(server, DOWN);
        pump(rt, "the focus moved", |rt| focused(rt) != before);
    }
    panic!("the row never had the focus");
}

#[test]
fn the_shell_shows_the_window_menu() {
    let mut harness = Harness::new();
    // Over the waits inside it, so that the one that is late is named.
    harness.timeout = Duration::from_secs(60);
    let socket = harness.socket_path();
    let state = &mut harness.server.state;
    state.trust.fake_starts = true;
    let stream = state.privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |server| {
        let shell = Shell::new(Apps::from_entries(Vec::new()), None);
        let mut rt = Runtime::connect(stream, shell, |s, ctl| s.start(ctl)).expect("the shell");
        pump(&mut rt, "the dock", |rt| rt.size(2).is_some());
        let (mut c, w, _d) = decorated(&socket, None);
        c.roundtrip();
        floating(&server, 1);
        c.roundtrip();
        c.ack_and_commit(&w);
        pump(&mut rt, "the window", |rt| rt.app().windows.len() == 1);
        let id = rt.app().windows.values().next().unwrap().identifier.clone();
        let act = |what| Action::Window(id.clone(), what);
        let closed = |rt: &mut Runtime<Shell>| {
            pump(rt, "the menu closed", |rt| rt.app().menu.is_none());
            // sash-wm may not have read it yet: the next click would go to the old menu.
            pump(rt, "its surface gone", |_| {
                let (tx, rx) = std::sync::mpsc::channel();
                server.on_server(move |h| {
                    let entries = &h.server.state.layers.entries;
                    tx.send(entries.iter().all(|e| e.namespace != "window-menu"))
                        .unwrap();
                });
                rx.recv().unwrap()
            });
        };

        // A right click in the bar's free part.
        let at = (FLOAT.x + 200, FLOAT.y + 10);
        click(&server, at, BTN_RIGHT);
        let rows = menu_rows(&mut rt);
        assert_eq!(
            rows[..3],
            [
                act(WindowAct::Minimize),
                act(WindowAct::Maximize(true)),
                act(WindowAct::OnTop(true)),
            ]
        );
        server.on_server(move |h| {
            let entries = &h.server.state.layers.entries;
            let menu = entries.iter().find(|e| e.namespace == "window-menu");
            let menu = menu.expect("its surface").rect;
            assert_eq!((menu.x, menu.y, menu.w), (at.0, at.1, 233));
        });
        choose(&mut rt, &server, &act(WindowAct::OnTop(true)));
        closed(&mut rt);
        // By keyboard: it is ticked now, and pressing it again ends it.
        server.on_server(|h| h.chord(&[ALT, W]));
        assert!(menu_rows(&mut rt).contains(&act(WindowAct::OnTop(false))));
        tap(&server, ESC);
        closed(&mut rt);
        // A press beside it only closes it.
        click(&server, at, BTN_RIGHT);
        menu_rows(&mut rt);
        click(&server, (FLOAT.x + 20, FLOAT.y + 200), BTN_LEFT);
        closed(&mut rt);
        // Maximise.
        click(&server, at, BTN_RIGHT);
        menu_rows(&mut rt);
        choose(&mut rt, &server, &act(WindowAct::Maximize(true)));
        closed(&mut rt);
        // The menu closes as the request is sent: sash-wm may not have read it yet.
        pump(&mut rt, "maximised", |_| {
            let (tx, rx) = std::sync::mpsc::channel();
            server.on_server(move |h| {
                let layout = &h.server.state.windows.layout;
                tx.send(layout.is_maximized(WindowId(1))).unwrap();
            });
            rx.recv().unwrap()
        });
        // The window goes while its menu is up: so does the menu.
        server.on_server(|h| h.chord(&[ALT, W]));
        menu_rows(&mut rt);
        c.destroy(w);
        c.roundtrip();
        closed(&mut rt);
    });
}

/// The Text Editor with text that is not saved asks however its window is closed: the bar's
/// Close, Close in the window menu and mod+C.
#[test]
fn closing_the_editor_asks_about_unsaved_text() {
    let mut harness = Harness::new();
    let state = &mut harness.server.state;
    state.trust.fake_starts = true;
    let editor = state.privileged_connection_for_tests_as(Role::TextEditor);
    let shell = state.privileged_connection_for_tests_as(Role::Shell);
    harness.run_with_remote(move |server| {
        let app = sash_text_editor::app::EditorApp::new(Vec::new(), None);
        let mut rt = Runtime::connect(editor, app, |a, ctl| a.start(ctl)).expect("the editor");
        let mut sh = Runtime::connect(
            shell,
            Shell::new(Apps::from_entries(Vec::new()), None),
            |s, ctl| s.start(ctl),
        )
        .expect("the shell");
        wait(&mut rt, "its bar in a tile", |a| {
            a.bar_items_for_tests(1).first().is_some_and(|r| r.x == 5)
        });
        pump(&mut sh, "the window", |rt| rt.app().windows.len() == 1);
        let id = sh.app().windows.values().next().unwrap().identifier.clone();
        floating(&server, 1);
        wait(&mut rt, "its bar", |a| {
            a.bar_items_for_tests(1).first().is_some_and(|r| r.x == 113)
        });
        rt.app_mut().with_doc_for_tests(1, |d| d.type_text("x"));
        for way in ["the bar", "the window menu", "mod+C"] {
            match way {
                "the bar" => click(&server, (FLOAT.x + 18, FLOAT.y + 18), BTN_LEFT),
                "mod+C" => server.on_server(|h| h.chord(&[ALT, C])),
                _ => {
                    server.on_server(|h| h.chord(&[ALT, W]));
                    menu_rows(&mut sh);
                    choose(&mut sh, &server, &Action::Close(vec![id.clone()]));
                    pump(&mut sh, "no menu", |rt| rt.app().menu.is_none());
                }
            }
            wait(&mut rt, way, |a| a.asking_for_tests(1));
            rt.app_mut().answer_for_tests(1, "Cancel");
            assert_eq!(rt.app().windows_for_tests(), 1, "{way}");
            assert_eq!(rt.app().text_for_tests(1), "x\n", "{way}");
        }
    });
}

#[cfg(debug_assertions)]
thread_local! {
    /// The one renderer of a run (the server's thread): what is drawn is kept for it.
    static GPU: RefCell<Option<smithay::backend::renderer::gles::GlesRenderer>> =
        const { RefCell::new(None) };
}

#[cfg(debug_assertions)] // frame_at_scale is debug-only
fn frame(h: &Harness, scale: f64) -> (usize, usize, Vec<u8>) {
    GPU.with_borrow_mut(|gpu| {
        super::gpu::frame_at_scale(gpu.get_or_insert_with(renderer), &h.server.state, scale)
    })
}

/// The bar and the window menu at 1, 1.5 and 2, dark and light, front, behind and tiled.
#[test]
#[ignore = "needs a GPU"]
#[cfg(debug_assertions)]
fn gpu_capture_window_bar() {
    use sash_theme::Appearance;
    for (appearance, theme, name) in [
        (Appearance::Dark, sash_ui::Theme::dark(), "dark"),
        (Appearance::Light, sash_ui::Theme::light(), "light"),
    ] {
        let mut harness = Harness::new();
        harness.timeout = Duration::from_secs(60);
        let socket = harness.socket_path();
        let state = &mut harness.server.state;
        state.trust.fake_starts = true;
        let layout = &mut state.windows.layout;
        layout.set_radius(crate::layout::shape::RADIUS);
        state.settings.values.appearance = appearance;
        state.appearance = appearance;
        let ours = state.privileged_connection_for_tests_as(Role::Calendar);
        let shell = state.privileged_connection_for_tests_as(Role::Shell);
        harness.run_with_remote(move |server| {
            let save = |what: &'static str| {
                server.on_server(move |h| {
                    for scale in [1.0, 1.5, 2.0] {
                        let (_, _, frame) = frame(h, scale);
                        super::gpu::save_frame(
                            &format!("bar-{what}-{name}-{scale}.png"),
                            scale,
                            &frame,
                        );
                    }
                });
            };
            let app = Filled::new(theme);
            let mut rt = Runtime::connect(ours, app, |a, ctl| a.start(ctl)).expect("the app");
            wait(&mut rt, "the tile", |a| a.place.buttons == Some(0));
            save("tile");
            floating(&server, 1);
            wait(&mut rt, "floating", |a| a.place.buttons == Some(102));
            // The pointer on minimise.
            server.on_server(|h| {
                h.pointer_to(f64::from(FLOAT.x + 1 + 85), f64::from(FLOAT.y + 18));
            });
            save("front");
            // The app's row is rounded with the window; its things and sash-wm's are there.
            server.on_server(move |h| {
                let (w, _, frame) = frame(h, 1.0);
                let at = |x: i32, y: i32| {
                    let i = ((FLOAT.y + y) as usize * w + (FLOAT.x + x) as usize) * 4;
                    [frame[i], frame[i + 1], frame[i + 2]]
                };
                let theme = sash_theme::Theme::of(appearance.mode());
                let [r, g, b, _] = theme.bar(true).rgba8();
                assert_eq!(at(60, 32), [r, g, b], "the bar's tone behind the row");
                assert_eq!(at(0, 0), at(-20, 0), "outside the corner");
                assert_ne!(at(1 + 17, 1 + 17), [r, g, b], "close");
                assert_ne!(at(1 + 113 + 14, 1 + 17), [r, g, b], "the app's New");
            });
            let (mut c, w, _d) = decorated(&socket, None);
            w.toplevel.set_title("Volume control".into());
            c.roundtrip();
            server.on_server(|h| {
                h.chord(&[ALT, super::harness::keys::F]);
                let layout = &mut h.server.state.windows.layout;
                layout.set_floating_rect(WindowId(2), Rect::new(250, 330, 400, 200));
                h.server.state.arrange();
                h.pointer_to(5.0, 5.0);
            });
            c.roundtrip();
            c.ack_and_commit(&w);
            wait(&mut rt, "behind", |a| !a.place.focused);
            save("behind");
            let shell_app = Shell::new(Apps::from_entries(Vec::new()), None);
            let mut sh =
                Runtime::connect(shell, shell_app, |s, ctl| s.start(ctl)).expect("the shell");
            pump(&mut sh, "the window", |rt| {
                rt.size(2).is_some() && rt.app().windows.len() == 2
            });
            click(&server, (400, 345), BTN_RIGHT);
            menu_rows(&mut sh);
            save("window-menu");
        });
    }
}

/// Whole frames with ten overlapping floating windows whose apps fill their bars, beside
/// the same ten with ordinary bars, at the owner's sizes; against 4.17 ms (240 Hz).
/// Run: `cargo test --release -p sash-wm -- --ignored --nocapture gpu_filled_bars_cost`.
#[test]
#[ignore = "needs a GPU"]
fn gpu_filled_bars_cost() {
    use super::gpu::{percentiles, ten_floating_on};
    use smithay::{
        backend::{
            allocator::Fourcc,
            renderer::{Bind, Offscreen, damage::OutputDamageTracker, gles::GlesTexture},
        },
        utils::{Physical, Size as Pixels, Transform},
    };
    let mut gpu = renderer();
    for (w, h) in [(5120, 1440), (3440, 1440)] {
        let size: Pixels<i32, Physical> = (w, h).into();
        let mut target: GlesTexture = gpu
            .create_buffer(Fourcc::Abgr8888, (w, h).into())
            .expect("offscreen buffer");
        for (name, filled) in [
            ("ordinary bars", false),
            ("filled bars", true),
            ("ordinary bars", false),
            ("filled bars", true),
        ] {
            let mut harness = Harness::new();
            if filled {
                ten_filled(&mut harness, (w, h));
            } else {
                ten_floating_on(&mut harness, true, (w, h));
            }
            let state = &mut harness.server.state;
            let layout = &mut state.windows.layout;
            layout.set_radius(crate::layout::shape::RADIUS);
            let mut times = Vec::new();
            for _ in 0..300 {
                let start = Instant::now();
                let elements = crate::render::output_elements(&harness.server.state, &mut gpu, 1.0);
                let mut framebuffer = gpu.bind(&mut target).expect("bind");
                let mut damage = OutputDamageTracker::new(size, 1.0, Transform::Normal);
                let clear = sash_theme::Theme::DARK.page.rgba_f32();
                let result = damage
                    .render_output(&mut gpu, &mut framebuffer, 0, &elements, clear)
                    .expect("render");
                result.sync.wait().expect("GPU done");
                times.push(start.elapsed());
            }
            percentiles(&format!("{w}x{h}, full frame, 10 windows, {name}"), times);
        }
    }
}

/// `ten_floating_on`'s windows, their bars filled by the apps.
fn ten_filled(harness: &mut Harness, (w, h): (i32, i32)) {
    harness.server.state.set_layout_area((w, h).into());
    let streams: Vec<_> = (0..10).map(|_| super::window_bar::app(harness)).collect();
    harness.run_with_remote(move |server| {
        let mut all = Vec::new();
        for stream in streams {
            let mut c = super::window_bar::client(stream);
            let (mut window, _row) = super::window_bar::filled(&mut c);
            // Written, as the ordinary windows': a file never written to is slow to read
            // the first time, and that was the first frame's 17 to 26 ms.
            window.color = 0xff40_6080;
            all.push((c, window));
        }
        server.on_server(move |harness| {
            let state = &mut harness.server.state;
            for i in 0..10 {
                state.focus_window(WindowId(i as u64 + 1));
                state.run_action(crate::keybinds::Action::ToggleFloating);
                let (x, y) = (20 + w / 20 * i, 20 + h / 20 * i);
                let rect = Rect::new(x, y, w * 9 / 20, h * 13 / 30);
                let layout = &mut state.windows.layout;
                layout.set_floating_rect(WindowId(i as u64 + 1), rect);
            }
            state.arrange();
        });
        for (c, window) in &mut all {
            c.roundtrip();
            c.ack_and_commit(window);
        }
        std::mem::forget(all);
    });
    for _ in 0..20 {
        harness.step();
    }
}
