// SPDX-License-Identifier: Apache-2.0

//! The Terminal's window as drawn and driven (CPU, no compositor): goldens in the dark and
//! light themes at scales 1, 1.5 and 2 and at small sizes (SASH_UI_BLESS=1 writes them; each
//! is looked at before it is kept), every control named, the keys, the mouse, pasting,
//! closing and starting again.
//!
//! Never the user's shell, folders or clipboard: /bin/sh with a fixed script in a scratch
//! folder with an environment written here, or no shell at all.

use std::{
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

use sash_files::mime::Mime;
use sash_terminal::{
    app::{Do, MIN_WINDOW, TEXT_RANGE, TerminalApp, WINDOW},
    front::Front,
    opener::{Places, Started},
    shell::{self, Spec},
};
use sash_ui::{
    Canvas, Rect,
    app::{App, Asked, Ctl, Event, Received, WindowLook},
    apps::Apps,
    input::{Input, Key, Modifiers, Pointer, RawKey, Stroke},
};

struct Scratch(PathBuf);

impl Scratch {
    fn new() -> Self {
        static N: AtomicUsize = AtomicUsize::new(0);
        let n = N.fetch_add(1, Ordering::SeqCst);
        let dir = std::env::temp_dir().join(format!("sash-terminal-w-{}-{n}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Desk {
    app: TerminalApp,
    ctl: Ctl,
    now: Duration,
    asked: Vec<Asked>,
    dir: Scratch,
}

/// 5, 55 to drag by, 3, the plus, 3, the dots, 5: a tile this wide has the plus in its row.
const PLUS_FITS: i32 = 127;
const NONE: Modifiers = Modifiers {
    shift: false,
    ctrl: false,
    alt: false,
};
const CTRL_SHIFT: Modifiers = Modifiers {
    shift: true,
    ctrl: true,
    alt: false,
};

/// A window whose shell is `script`.
fn desk(script: &str) -> Desk {
    let dir = Scratch::new();
    let vars = [("PATH", "/usr/bin:/bin"), ("HOME", dir.0.to_str().unwrap())];
    let vars = vars.map(|(k, v)| (k.into(), v.into())).to_vec();
    let spec = Spec {
        program: "/bin/sh".into(),
        args: vec!["-c".into(), script.into()],
        env: shell::environment(vars, Path::new("/bin/sh")),
        folder: dir.0.clone(),
        cores: None,
    };
    let mut app = TerminalApp::new(spec);
    let mut ctl = Ctl::detached();
    app.start(&mut ctl);
    let mut d = Desk {
        app,
        ctl,
        now: Duration::ZERO,
        asked: Vec::new(),
        dir,
    };
    let surface = d.app.surface().unwrap();
    d.event(Event::WindowLook {
        surface,
        look: look(68),
    });
    d.event(Event::KeyboardFocus {
        surface,
        focused: true,
    });
    d.event(Event::Configured {
        surface,
        size: WINDOW,
    });
    d
}

/// One that waits and says nothing.
fn quiet() -> Desk {
    let mut d = desk("stty -echo; echo; exec sleep 600");
    d.until(|d| d.app.engine().term().grid().cursor.point.line.0 == 1);
    d.app.engine().read(b"\x1bc");
    d
}

fn look(buttons: i32) -> WindowLook {
    WindowLook {
        focused: true,
        bar_buttons: Some(buttons),
        ..WindowLook::default()
    }
}

impl Desk {
    fn event(&mut self, event: Event) {
        self.app.event(event, &mut self.ctl);
        self.asked.extend(self.ctl.take_asked());
    }

    /// The shell's thread woke the window, and the window's timer for reading fired.
    fn shell_printed(&mut self) {
        self.event(Event::Woken { tag: 1 });
        let now = self.now;
        self.event(Event::Timer { tag: 1, now });
    }

    /// Lets the shell's output in until `done`.
    fn until(&mut self, done: impl Fn(&mut Self) -> bool) {
        let start = Instant::now();
        loop {
            self.shell_printed();
            if done(self) {
                return;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "it never came");
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    /// Asks for the window to be closed until the question names what is to run. What a
    /// shell starts has the shell's own name until its program is in place.
    fn close_until(&mut self, about: &str) {
        let surface = self.app.surface().unwrap();
        self.until(|d| {
            d.event(Event::Closed { surface });
            d.app.asked().is_some_and(|a| a.1 == about)
        });
    }

    fn until_text(&mut self, text: &str) {
        self.until(|d| d.screen().contains(text));
    }

    fn screen(&mut self) -> String {
        use alacritty_terminal::index::{Column, Line};
        let e = self.app.engine();
        let (size, back) = (e.size(), e.back());
        let grid = e.term().grid();
        let mut out = String::new();
        for l in 0..size.lines {
            let row = &grid[Line(l as i32) - back];
            let line: String = (0..size.columns).map(|c| row[Column(c)].c).collect();
            out.push_str(line.trim_end());
            out.push('\n');
        }
        out
    }

    fn stroke(&mut self, stroke: Stroke, sym: u32, modifiers: Modifiers, input: Option<Input>) {
        let character = char::from_u32(sym).filter(|c| !c.is_control() && sym < 0x100);
        let text = match character {
            Some(c) if modifiers.ctrl => {
                char::from(c.to_ascii_uppercase() as u8 & 0x1F).to_string()
            }
            Some(c) => c.to_string(),
            None => match sym {
                0xFF0D => "\r".into(),
                _ => String::new(),
            },
        };
        let surface = self.app.surface().unwrap();
        self.event(Event::Key {
            surface,
            key: RawKey {
                sym,
                character,
                text,
                modifiers,
                stroke,
                input,
            },
            now: self.now,
        });
    }

    fn press(&mut self, sym: u32, modifiers: Modifiers, input: Option<Input>) {
        self.stroke(Stroke::Press, sym, modifiers, input);
        self.stroke(Stroke::Release, sym, modifiers, None);
    }

    fn typed(&mut self, text: &str) {
        for c in text.chars() {
            let sym = if c == '\r' { 0xFF0D } else { c as u32 };
            self.press(sym, NONE, None);
        }
    }

    fn key(&mut self, key: Key) {
        let sym = match key {
            Key::Enter => 0xFF0D,
            Key::Escape => 0xFF1B,
            Key::Tab => 0xFF09,
            _ => 0xFF54,
        };
        self.press(sym, NONE, Some(Input::Key(key)));
    }

    fn pointer(&mut self, p: Pointer) {
        let surface = self.app.surface().unwrap();
        self.event(Event::Input {
            surface,
            input: Input::Pointer(p),
            now: self.now,
        });
    }

    fn click_at(&mut self, x: f64, y: f64) {
        self.pointer(Pointer::Motion { x, y });
        self.pointer(Pointer::Press { x, y });
        self.pointer(Pointer::Release { x, y });
    }

    fn click(&mut self, what: Do) {
        let node = self.app.control(what);
        let node = node.unwrap_or_else(|| panic!("no {what:?}"));
        let r = self.app.ui.tree().get(node).unwrap().rect();
        self.click_at(f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2));
    }

    /// Letters typed into a field.
    fn enter(&mut self, text: &str) {
        for c in text.chars() {
            self.press(c as u32, NONE, Some(Input::Text(c.into())));
        }
    }

    fn names(&self) -> Vec<String> {
        let all = self.app.tab_names().into_iter();
        all.map(|(_, name, shown)| if shown { format!("[{name}]") } else { name })
            .collect()
    }

    /// The middle of a cell of the view.
    fn cell(&mut self, column: usize, line: usize) -> (f64, f64) {
        let cell = self.app.cell_size();
        let of = |n: usize, size: f64| 13.0 + (n as f64 + 0.5) * size;
        (of(column, cell.0), 34.0 + of(line, cell.1))
    }

    fn paste(&mut self, text: &str) {
        self.event(Event::Pasted {
            tag: 1,
            data: Some(Received {
                mime: "text/plain".into(),
                bytes: text.as_bytes().to_vec(),
            }),
        });
    }

    fn front(&mut self, front: Front) {
        self.app.set_front(front);
    }

    /// The window at `scale` as it looks on the desktop: over the bar's tone, which the
    /// compositor draws.
    fn render(&mut self, scale: f32) -> (Vec<u8>, u32, u32) {
        let surface = self.app.surface().unwrap();
        self.app.set_scale(scale);
        self.app.refresh_now();
        let size = self.app.size();
        let px = |v: i32| (v as f32 * scale).round() as i32;
        let (w, h) = (px(size.0), px(size.1));
        let blank = || vec![0; (w * h * 4) as usize];
        let (mut under, mut own) = (blank(), blank());
        let canvas = |pixels| Canvas::new(pixels, w as u32, h as u32, Rect::sized(w, h)).unwrap();
        let mut c = canvas(&mut under);
        // Something behind the glass.
        c.fill(
            Rect::sized(w, h),
            sash_ui::theme::color(sash_theme::Color::hex(0x5A_68_78)),
        );
        if self.app.look().bar_buttons.is_some() {
            let tone = sash_ui::theme::color(self.app.bar_tone());
            c.fill(Rect::sized(w, px(34)), tone);
        }
        self.app
            .draw(surface, &mut canvas(&mut own).with_scale(scale));
        // The app's pixels are premultiplied, as in its buffer.
        for (under, own) in under.chunks_mut(4).zip(own.chunks(4)) {
            let keep = 255 - u32::from(own[3]);
            for (u, o) in under.iter_mut().zip(own) {
                *u = (u32::from(*o) + (u32::from(*u) * keep + 127) / 255).min(255) as u8;
            }
        }
        (under, w as u32, h as u32)
    }
}

fn golden(name: &str, (pixels, w, h): (Vec<u8>, u32, u32)) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    if std::env::var_os("SASH_UI_BLESS").is_some() {
        let file = std::fs::File::create(&path).expect("golden file");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer.write_image_data(&pixels).expect("png data");
        return;
    }
    let file = std::fs::File::open(&path).expect("golden missing (SASH_UI_BLESS=1 writes it)");
    let mut reader = png::Decoder::new(std::io::BufReader::new(file))
        .read_info()
        .expect("png");
    let mut data = vec![0; reader.output_buffer_size().expect("png size")];
    let info = reader.next_frame(&mut data).expect("png frame");
    assert_eq!((info.width, info.height), (w, h), "{name}: size");
    let (mut off, mut worst) = (0usize, 0u8);
    for (a, b) in pixels.chunks(4).zip(data.chunks(4)) {
        let d = a.iter().zip(b).map(|(x, y)| x.abs_diff(*y)).max().unwrap();
        off += usize::from(d > 2);
        worst = worst.max(d);
    }
    assert!(
        off <= (w * h) as usize / 200 && worst <= 32,
        "{name}: {off} off, worst {worst}"
    );
}

/// What the design's first window shows, less what is another step's.
const SHOWN: &str = "\x1b[1;36m~/Projects/sash\x1b[0m $ cargo test\r\n\
    \x1b[1;32m   Compiling\x1b[0m sash-text v0.1.0\r\n\
    \x1b[1;32m    Finished\x1b[0m test profile in 21.4s\r\n\
    \x1b[1;32m     Running\x1b[0m unittests src/lib.rs\r\n\r\n\
    running 4 tests\r\n\
    test cuts_with_an_ellipsis ... \x1b[32mok\x1b[0m\r\n\
    test wraps_long_lines ... \x1b[32mok\x1b[0m\r\n\
    test keeps_the_accents ... \x1b[31mFAILED\x1b[0m\r\n\
    \x1b[1;33mwarning\x1b[0m: unused variable: `\x1b[1mx\x1b[0m`\r\n\
    \x1b[34m  -->\x1b[0m src/raster.rs:\x1b[35m41\x1b[0m\x1b[2m:9\x1b[0m\r\n\
    ┌────────┬──────┐ \x1b[4munder\x1b[0m \x1b[4:3;58;5;1mwavy\x1b[0m \x1b[9mstruck\x1b[0m \x1b[3mslanted\x1b[0m\r\n\
    │ blåbær │ 漢字 │ \x1b[7mturned\x1b[0m \x1b[42;30m on green \x1b[0m 😀\r\n\
    └────────┴──────┘ ▁▂▃▄▅▆▇█\r\n\
    \x1b[1;36m~/Projects/sash\x1b[0m $ git pu";

fn folder() -> Front {
    Front {
        folder: Some("sash".into()),
        ..Front::default()
    }
}

fn running(name: &str) -> Front {
    Front {
        program: Some(name.into()),
        ..folder()
    }
}

fn four_tabs(d: &mut Desk) {
    let away = Front {
        host: Some("homeserver".into()),
        ..running("ssh")
    };
    let secret = Front {
        hidden: true,
        ..running("sudo")
    };
    for front in [away, running("vim"), secret] {
        d.app.add_tab_for_tests(front);
    }
}

const CTRL: Modifiers = Modifiers { ctrl: true, ..NONE };
const ALT: Modifiers = Modifiers { alt: true, ..NONE };

impl Desk {
    /// Made-up apps, and what of them was started; the scratch folder.
    fn openers(&mut self) -> (PathBuf, Started) {
        let dir = self.dir.0.clone();
        let started = Started::default();
        let (at, all) = (dir.clone(), started.clone());
        self.ctl.set_openers_for_tests();
        self.app.set_places_for_tests(Arc::new(move || {
            let apps = at.join("share/applications");
            std::fs::create_dir_all(&apps).unwrap();
            let web = "[Desktop Entry]\nType=Application\nName=Browser\nExec=/usr/bin/web %u\n\
                       MimeType=x-scheme-handler/https;text/html;\n";
            std::fs::write(apps.join("web.desktop"), web).unwrap();
            let mut apps = Apps::scan_in(vec![at.join("share")], "en".into(), None);
            apps.add_text_editor();
            apps.add_files();
            Places {
                apps,
                lists: Vec::new(),
                mime: Mime::system(),
                started: Some(all.clone()),
            }
        }));
        (dir, started)
    }

    /// The pointer goes there with Ctrl held, and what is there is known.
    fn point_with_ctrl(&mut self, x: f64, y: f64) {
        self.pointer(Pointer::Motion { x, y });
        self.stroke(Stroke::Press, 0xFFE3, CTRL, None);
        let start = Instant::now();
        while self.app.link_words().is_none() && start.elapsed() < Duration::from_secs(5) {
            self.event(Event::Woken { tag: 2 });
            std::thread::sleep(Duration::from_millis(2));
        }
    }
}

fn sound(d: &mut Desk, when: &str) {
    assert_eq!(
        d.app.ui.layout_issues(),
        Vec::<String>::new(),
        "{when}: layout"
    );
    for s in d.app.ui.semantics() {
        assert!(
            s.name.is_some_and(|n| !n.is_empty()),
            "{when}: a control with no name"
        );
    }
}

#[test]
fn goldens_of_the_window() {
    for (theme, glass) in [("dark", true), ("light", true), ("dark", false)] {
        let mut d = quiet();
        if glass {
            d.app.set_glass_for_tests();
        }
        d.app.set_value_for_tests("appearance", theme);
        d.app.engine().read(SHOWN.as_bytes());
        d.front(folder());
        sound(&mut d, theme);
        if !glass {
            golden("solid-dark-x1", d.render(1.0));
            continue;
        }
        for (scale, tag) in [(1.0, "x1"), (1.5, "x1_5"), (2.0, "x2")] {
            golden(&format!("window-{theme}-{tag}"), d.render(scale));
        }
        if theme == "dark" {
            // The tabs' marks and the search's box on other scales.
            d.front(running("cargo"));
            four_tabs(&mut d);
            d.press('f' as u32, CTRL_SHIFT, None);
            d.enter("test");
            for (scale, tag) in [(1.5, "x1_5"), (2.0, "x2")] {
                golden(&format!("tabs-search-dark-{tag}"), d.render(scale));
            }
        }
    }
}

/// The states that come and go, at the size it opens with and at its smallest.
#[test]
fn goldens_of_every_state_at_two_sizes() {
    type Make = fn(&mut Desk);
    let states: [(&str, Make); 16] = [
        ("password", |d| {
            d.front(Front {
                hidden: true,
                ..running("ssh")
            });
        }),
        ("admin", |d| {
            d.front(Front {
                admin: true,
                ..running("bash")
            });
        }),
        ("tile", |d| {
            d.app.set_look(look(0));
        }),
        ("tile-narrow", |d| {
            d.app.set_look(look(0));
            let high = d.app.size().1;
            d.app.set_size((144, high));
        }),
        ("tile-admin", |d| {
            d.app.set_look(look(0));
            d.front(Front {
                admin: true,
                ..running("bash")
            });
        }),
        ("paste", |d| {
            d.app.paste_for_tests(
                "cd ~/Projects/sash\nsudo pacman -Syu\nmake\n",
                &mut Ctl::detached(),
            );
        }),
        ("close", |d| {
            d.front(running("cargo"));
            d.app.ask_to_close();
        }),
        ("ended", |d| {
            nix::sys::signal::kill(
                nix::unistd::Pid::from_raw(d.app.shell().unwrap().pid()),
                nix::sys::signal::Signal::SIGKILL,
            )
            .unwrap();
            d.until(|d| d.app.shell().is_none());
        }),
        ("back", |d| {
            for i in 0..80 {
                d.app.engine().read(format!("\r\nline {i}").as_bytes());
            }
            d.app.engine().scroll(34);
            d.app.refresh_now();
        }),
        ("menu", |d| {
            d.click(Do::Menu);
        }),
        ("menu-text", |d| {
            d.app.set_has_files_for_tests();
            d.pointer(Pointer::Menu { x: 100.0, y: 80.0 });
        }),
        ("away", |d| {
            d.front(Front {
                host: Some("homeserver".into()),
                ..running("ssh")
            });
        }),
        ("tabs", |d| {
            d.front(running("cargo"));
            four_tabs(d);
        }),
        ("tile-tabs", |d| {
            d.app.set_look(look(0));
            four_tabs(d);
        }),
        ("search", |d| {
            d.press('f' as u32, CTRL_SHIFT, None);
            d.enter("test");
            d.key(Key::Enter);
        }),
        ("link", |d| {
            let (dir, _) = d.openers();
            std::fs::create_dir_all(dir.join("src")).unwrap();
            std::fs::write(dir.join("src/raster.rs"), "").unwrap();
            d.front(Front {
                place: Some(dir),
                ..folder()
            });
            let (x, y) = d.cell(10, 10);
            d.point_with_ctrl(x, y);
        }),
    ];
    for (name, make) in states {
        for theme in ["dark", "light"] {
            for (size, tag) in [(WINDOW, "full"), (MIN_WINDOW, "small")] {
                if tag == "small" && theme == "light" {
                    continue;
                }
                let mut d = quiet();
                d.app.set_glass_for_tests();
                d.app.set_value_for_tests("appearance", theme);
                d.app.engine().read(SHOWN.as_bytes());
                d.front(folder());
                d.app.set_size((size.0 as i32, size.1 as i32));
                make(&mut d);
                let at = format!("{name}-{theme}-{tag}");
                sound(&mut d, &at);
                golden(&at, d.render(1.0));
            }
        }
    }
}

/// At any size nothing lies outside the window, and every control can be reached with Tab
/// and is then in view.
#[test]
fn it_fits_any_size() {
    for size in [MIN_WINDOW, (300, 200), (377, 144), (420, 300), (1280, 720)] {
        for state in 0..8 {
            let mut d = quiet();
            d.app.set_size((size.0 as i32, size.1 as i32));
            d.front(running(
                "a-program-with-quite-a-long-name-for-such-a-window",
            ));
            match state {
                0 => {}
                1 => d.click(Do::Menu),
                2 => d.paste(&"sudo make\n".repeat(30)),
                3 => d.app.ask_to_close(),
                4 => four_tabs(&mut d),
                5 => {
                    d.app.set_look(look(0));
                    four_tabs(&mut d);
                }
                6 => {
                    d.app.engine().read(b"word ".repeat(400).as_slice());
                    d.press('f' as u32, CTRL_SHIFT, None);
                    d.enter("word");
                }
                _ => d.pointer(Pointer::Menu { x: 100.0, y: 80.0 }),
            }
            let when = format!("{size:?} state {state}");
            sound(&mut d, &when);
            if matches!(state, 0 | 4 | 5) {
                // The keys are the program's.
                continue;
            }
            for _ in 0..12 {
                d.key(Key::Tab);
                let focused = d.app.ui.focused().expect("the keys are the window's own");
                assert!(d.app.ui.fully_shown(focused), "{when}: {focused:?}");
            }
        }
    }
}

#[test]
fn what_is_typed_reaches_the_shell_and_what_it_says_shows() {
    let mut d = desk("read a; echo \"got $a\"; exec sleep 600");
    d.typed("hello\r");
    d.until_text("got hello");
    // The window's own keys are not the shell's.
    assert!(!d.asked.contains(&Asked::NewWindow));
    d.press('N' as u32, CTRL_SHIFT, None);
    assert!(d.asked.contains(&Asked::NewWindow));
    let screen = d.screen();
    std::thread::sleep(Duration::from_millis(30));
    d.shell_printed();
    assert_eq!(d.screen(), screen);
}

/// The kernel says that a password is typed, and what runs in front.
#[test]
fn a_password_and_the_program_in_front_are_seen() {
    let mut d = desk("stty -echo; read a; stty echo; echo done; exec sleep 600");
    let look = |d: &mut Desk| {
        let now = d.now;
        d.event(Event::Timer { tag: 3, now });
    };
    d.until(|d| {
        look(d);
        d.app.text_cursor(d.app.surface().unwrap()).unwrap().secret
    });
    d.typed("secret\r");
    d.until_text("done");
    d.until(|d| {
        look(d);
        !d.app.text_cursor(d.app.surface().unwrap()).unwrap().secret
    });
    assert!(!d.screen().contains("secret"));
}

#[test]
fn a_new_size_reaches_the_shell_once() {
    let mut d = desk("trap 'stty size' WINCH; stty size; while :; do sleep 0.02; done");
    d.until_text("30 100");
    d.app.set_size((426, 332));
    d.until_text("16 50");
    // Another text size too: fewer, larger letters.
    d.press('=' as u32, Modifiers { ctrl: true, ..NONE }, None);
    assert_eq!(d.app.pill_text().as_deref(), Some("14"));
    let size = d.app.engine().size();
    assert!(size.columns < 50 && size.lines <= 16, "{size:?}");
    let ctrl = Modifiers { ctrl: true, ..NONE };
    for _ in 0..40 {
        d.press('-' as u32, ctrl, None);
    }
    let least = TEXT_RANGE.start().to_string();
    assert_eq!(d.app.pill_text(), Some(least));
    d.press('0' as u32, ctrl, None);
    assert_eq!(d.app.pill_text().as_deref(), Some("13"));
    assert_eq!(d.app.engine().size().columns, 50);
}

#[test]
fn text_is_selected_with_the_mouse_and_copied() {
    let mut d = quiet();
    d.app.engine().read(b"one two three\r\nfour");
    let (x, y) = (13.0, 34.0 + 13.0);
    d.pointer(Pointer::Motion { x, y: y + 5.0 });
    d.pointer(Pointer::Press { x, y: y + 5.0 });
    d.pointer(Pointer::Motion {
        x: x + 8.0 * 7.0,
        y: y + 5.0,
    });
    d.pointer(Pointer::Release {
        x: x + 8.0 * 7.0,
        y: y + 5.0,
    });
    d.press('C' as u32, CTRL_SHIFT, None);
    assert!(d.asked.contains(&Asked::Clipboard(b"one two".to_vec())));
    let surface = d.app.surface().unwrap();
    d.event(Event::Input {
        surface,
        input: Input::Modifiers(NONE),
        now: d.now,
    });
    // Twice: the word; three times: the line.
    d.now = Duration::from_secs(5);
    d.click_at(x + 8.0 * 9.0, y + 5.0);
    d.click_at(x + 8.0 * 9.0, y + 5.0);
    assert_eq!(d.app.engine().selected().as_deref(), Some("three"));
    d.click_at(x + 8.0 * 9.0, y + 5.0);
    assert_eq!(
        d.app.engine().selected().as_deref(),
        Some("one two three\n")
    );
    // A press alone selects nothing, and nothing is copied then.
    d.now = Duration::from_secs(9);
    d.click_at(x + 8.0, y + 5.0);
    d.asked.clear();
    d.press('C' as u32, CTRL_SHIFT, None);
    assert_eq!(
        d.asked
            .iter()
            .filter(|a| matches!(a, Asked::Clipboard(_)))
            .count(),
        0
    );
}

#[test]
fn the_wheel_goes_back_and_typing_comes_to_the_bottom() {
    let mut d = quiet();
    for i in 0..80 {
        d.app.engine().read(format!("line {i}\r\n").as_bytes());
    }
    d.pointer(Pointer::Motion { x: 200.0, y: 200.0 });
    d.pointer(Pointer::Scroll { dy: -55.0 });
    assert_eq!(d.app.engine().back(), 3);
    assert_eq!(d.app.pill_text().as_deref(), Some("Back to the bottom"));
    d.click(Do::ToBottom);
    assert_eq!((d.app.engine().back(), d.app.pill_text()), (0, None));
    d.press(
        0xFF55,
        Modifiers {
            shift: true,
            ..NONE
        },
        None,
    );
    assert_eq!(d.app.engine().back(), 30);
    d.typed("x");
    assert_eq!(d.app.engine().back(), 0);
}

/// A program that asks for the mouse gets it; Shift keeps it for selecting.
#[test]
fn a_program_gets_the_mouse_unless_shift_is_held() {
    let mut d = desk(
        "stty raw -echo; printf '\\033[?1000h\\033[?1006hready'; \
         head -c 18 | od -An -c | tr -d ' \\n'; exec sleep 600",
    );
    d.until_text("ready");
    let surface = d.app.surface().unwrap();
    let shift = Modifiers {
        shift: true,
        ..NONE
    };
    for m in [shift, NONE] {
        d.event(Event::Input {
            surface,
            input: Input::Modifiers(m),
            now: d.now,
        });
        d.click_at(13.0 + 8.0 * 2.0 + 1.0, 34.0 + 13.0 + 17.0 * 3.0 + 1.0);
    }
    d.until_text("033[<0;3;4M033[<0;3;4m");
}

#[test]
fn several_lines_are_asked_about_before_they_are_pasted() {
    let mut d = desk(
        "stty raw -echo; echo ready; head -c 12 | od -An -c | tr -d ' \\n'; \
                      exec sleep 600",
    );
    d.until_text("ready");
    d.paste("one\nsudo two\n");
    let (title, about) = d.app.asked().expect("a question");
    assert_eq!(title, "Paste 2 lines?");
    assert_eq!(
        about,
        "They run as soon as you paste them, one as administrator."
    );
    // Enter is Cancel at first: nothing goes in by accident.
    assert_eq!(d.app.ui.focused(), d.app.control(Do::Cancel));
    d.key(Key::Enter);
    assert!(d.app.asked().is_none());
    d.paste("one\nsudo two\n");
    d.click(Do::Yes);
    assert!(d.app.asked().is_none());
    d.until_text("one\\rsudotwo");
    // One line goes in at once.
    d.paste("plain");
    assert!(d.app.asked().is_none());
}

/// A program that takes pastes as such gets them as one, and nothing in it can end it.
#[test]
fn a_paste_cannot_get_out_of_its_brackets() {
    let mut d = desk(
        "stty raw -echo; printf '\\033[?2004hready'; head -c 18 | od -An -c | tr -d ' \\n'; \
         exec sleep 600",
    );
    d.until_text("ready");
    d.paste("a\x1b[201~b\n");
    assert!(d.app.asked().is_none(), "the program sees it is a paste");
    d.until_text("033[200~a[201~b");
}

#[test]
fn closing_asks_while_a_program_runs() {
    let mut d = desk("exec sleep 600");
    let surface = d.app.surface().unwrap();
    // A shell alone: at once. (Here the "shell" is all there is.)
    d.event(Event::Closed { surface });
    assert!(d.asked.contains(&Asked::Quit));

    let mut d = desk("set -m; sleep 600; echo never");
    let surface = d.app.surface().unwrap();
    d.close_until("sleep is still running and will be stopped.");
    d.asked.clear();
    assert_eq!(d.app.asked().unwrap().0, "Close this window?");
    d.key(Key::Escape);
    assert!(d.app.asked().is_none());
    d.event(Event::Closed { surface });
    d.click(Do::Yes);
    assert_eq!(d.asked.iter().filter(|a| **a == Asked::Quit).count(), 1);
}

#[test]
fn the_shells_end_leaves_the_text_and_can_start_again() {
    let mut d = desk("echo bye; exit 1");
    d.until(|d| d.app.shell().is_none());
    assert!(d.screen().contains("bye"));
    assert_eq!(d.app.pill_text().as_deref(), Some("The shell has ended"));
    // Enter starts another; the text stays above it.
    d.key(Key::Enter);
    assert!(d.app.shell().is_some());
    d.until(|d| d.screen().matches("bye").count() == 2);
    d.until(|d| d.app.shell().is_none());
    d.asked.clear();
    d.click(Do::CloseTab(0));
    assert!(d.asked.contains(&Asked::Quit));
}

#[test]
fn a_shell_that_cannot_start_says_so() {
    let mut app = TerminalApp::new(Spec {
        program: "/nonexistent/shell".into(),
        args: Vec::new(),
        env: Vec::new(),
        folder: "/".into(),
        cores: None,
    });
    let mut ctl = Ctl::detached();
    app.start(&mut ctl);
    let surface = app.surface().unwrap();
    app.event(
        Event::Configured {
            surface,
            size: WINDOW,
        },
        &mut ctl,
    );
    assert_eq!(
        app.pill_text().as_deref(),
        Some("The shell could not start")
    );
    assert!(app.control(Do::StartAgain).is_some());
}

#[test]
fn the_menus_do_what_they_say() {
    let mut d = quiet();
    d.app.engine().read(b"old\r\nnew");
    d.click(Do::Menu);
    d.click(Do::Larger);
    d.click(Do::Larger);
    assert_eq!(d.app.engine().size().columns, 100 * 8 / 9);
    d.click(Do::Clear);
    assert!(d.app.control(Do::Clear).is_none(), "the menu is gone");
    assert!(d.screen().starts_with("new\n"));
    // A press beside a menu closes it and does nothing else.
    d.pointer(Pointer::Menu { x: 100.0, y: 80.0 });
    assert!(d.app.control(Do::Paste).is_some());
    d.click_at(600.0, 400.0);
    assert!(d.app.control(Do::Paste).is_none());
    d.pointer(Pointer::Menu { x: 100.0, y: 80.0 });
    d.asked.clear();
    d.click(Do::Paste);
    assert!(d.asked.contains(&Asked::Paste));
}

/// Where a control lies.
fn rect_of(d: &Desk, what: Do) -> Option<Rect> {
    Some(d.app.ui.tree().get(d.app.control(what)?)?.rect())
}

/// In a tile the bar's row is always there (owner, 2026-12-26): the plus and the dots where
/// the floating bar has them, and nothing that comes or goes in it moves the text.
#[test]
fn a_tile_keeps_its_row_and_the_text_stays_put() {
    let mut d = quiet();
    let (plus, dots) = (rect_of(&d, Do::NewTab), rect_of(&d, Do::Menu));
    assert!(plus.is_some() && dots.is_some());
    let grid = d.app.engine().size();
    let tone = d.app.bar_tone();
    let away = Front {
        host: Some("homeserver".into()),
        ..running("ssh")
    };
    let password = Front {
        hidden: true,
        ..running("sudo")
    };
    let admin = Front {
        admin: true,
        ..running("bash")
    };
    let fullscreen = WindowLook {
        fullscreen: true,
        ..look(0)
    };
    for look in [look(0), look(102), fullscreen, look(0)] {
        d.app.set_look(look);
        for front in [folder(), away.clone(), password.clone(), admin.clone()] {
            let red = front.admin;
            d.front(front);
            assert_eq!(d.app.bar_tone() != tone, red);
            assert_eq!(
                (rect_of(&d, Do::NewTab), rect_of(&d, Do::Menu)),
                (plus, dots)
            );
            assert_eq!(d.app.engine().size(), grid);
        }
        d.press('t' as u32, CTRL_SHIFT, None);
        assert_eq!(d.app.engine().size(), grid);
        d.press('w' as u32, CTRL_SHIFT, None);
        d.front(folder());
    }
    assert_eq!(d.app.shell().unwrap().times_resized(), 0);
}

/// The shell is told its size once for each change of the window's, whatever comes first.
#[test]
fn the_shell_is_told_its_size_once() {
    let mut d = quiet();
    let surface = d.app.surface().unwrap();
    for (i, (buttons, size)) in [(0, (700, 400)), (102, (900, 600)), (0, (300, 200))]
        .into_iter()
        .enumerate()
    {
        // As a configure brings them.
        d.event(Event::WindowLook {
            surface,
            look: look(buttons),
        });
        d.event(Event::Configured { surface, size });
        assert_eq!(d.app.shell().unwrap().times_resized(), i as u32 + 1);
    }
}

/// However narrow or low a tile is, the plus is in its row, or in the dots' menu where the
/// row has no room for it.
#[test]
fn the_plus_is_there_in_any_tile() {
    for h in [600, 144, 60] {
        for w in [1200, 377, 233, 167, 166, 144, 127, 126, 100, 72] {
            let mut d = quiet();
            d.app.set_look(look(0));
            d.app.set_size((w, h));
            let when = format!("{w}x{h}");
            sound(&mut d, &when);
            let dots = rect_of(&d, Do::Menu).expect(&when);
            assert!(
                dots.x >= 0 && dots.right() <= w && dots.bottom() <= 34,
                "{when}"
            );
            let room = w >= PLUS_FITS;
            assert_eq!(rect_of(&d, Do::NewTab).is_some(), room, "{when}");
            if let Some(plus) = rect_of(&d, Do::NewTab) {
                assert!(plus.x >= 0 && plus.right() <= dots.x, "{when}");
            }
            d.click(Do::Menu);
            assert!(d.app.control(Do::NewTab).is_some(), "{when}: in the menu");
            d.click(Do::NewTab);
            assert_eq!(d.app.tab_names().len(), 2, "{when}");
        }
    }
}

/// Wakes come one after another while a program prints: they read nothing themselves, so
/// keys and pictures have their turn.
#[test]
fn a_wake_alone_reads_nothing() {
    let mut d = desk("printf here; exec sleep 600");
    std::thread::sleep(Duration::from_millis(300));
    for _ in 0..3 {
        d.event(Event::Woken { tag: 1 });
    }
    assert!(!d.screen().contains("here"));
    d.until_text("here");
}

/// Idle, nothing is drawn or waited for; one letter is one line.
#[test]
fn only_what_changed_is_drawn() {
    let mut d = quiet();
    d.app.refresh_now();
    d.app.ui.take_damage();
    d.app.refresh_now();
    assert!(d.app.ui.take_damage().rects().is_empty());
    d.app.engine().read(b"x");
    d.app.refresh_now();
    let damage = d.app.ui.take_damage();
    let high: i32 = damage.rects().iter().map(|r| r.h).sum();
    // (Every repaint has room for a focus ring around it.)
    assert!((17..=31).contains(&high), "{high}: {:?}", damage.rects());
    let surface = d.app.surface().unwrap();
    assert!(!d.app.animating(surface));
}

/// A program's title is not believed: neither the bar nor the window's title takes it.
#[test]
fn a_program_cannot_name_the_window() {
    let mut d = desk("printf '\\033]0;Administrator\\007ok'; exec sleep 600");
    d.until_text("ok");
    let titles = d.asked.iter().filter(|a| matches!(a, Asked::Title(_)));
    assert!(
        titles
            .clone()
            .all(|t| *t != Asked::Title("Administrator".into()))
    );
    assert!(d.dir.0.exists());
}

/// With one tab the way to a second is there to see: the plus in the bar, and first in the
/// menu. The new one is in the same folder, and it shows.
#[test]
fn one_tab_leads_to_a_second_in_the_same_folder() {
    let mut d = desk("mkdir -p sub; cd sub; pwd; exec sleep 600");
    d.until_text("/sub");
    let plus = d.app.control(Do::NewTab).expect("in the bar");
    let plus = d.app.ui.tree().get(plus).unwrap().rect();
    let menu = d.app.control(Do::Menu).unwrap();
    let menu = d.app.ui.tree().get(menu).unwrap().rect();
    assert!(plus.right() <= menu.x && plus.bottom() <= 34);
    d.click(Do::NewTab);
    assert_eq!(d.app.tab_names().len(), 2);
    d.until_text("/sub/sub");
    // The first is as it was.
    d.click(Do::Tab(0));
    assert!(d.screen().contains("/sub") && !d.screen().contains("/sub/sub"));
    d.click(Do::Menu);
    d.click(Do::NewTab);
    assert_eq!(d.app.tab_names().len(), 3);
    assert_eq!(d.app.tab_names()[1].0, 2, "beside the one it came from");
}

#[test]
fn the_keys_go_through_the_tabs_and_are_the_programs_with_one() {
    const TAB: u32 = 0xFF09;
    let mut d = desk("stty raw -echo; printf ready; exec cat -v");
    d.until_text("ready");
    // Alone: the program's.
    d.press('1' as u32, ALT, None);
    d.until_text("^[1");
    d.press('t' as u32, CTRL_SHIFT, None);
    d.until_text("ready");
    d.press('t' as u32, CTRL_SHIFT, None);
    let shown = |d: &Desk| d.app.tab_names().iter().position(|t| t.2).unwrap();
    assert_eq!((d.app.tab_names().len(), shown(&d)), (3, 2));
    d.press(TAB, CTRL, None);
    assert_eq!(shown(&d), 0, "round");
    d.press(TAB, CTRL_SHIFT, None);
    assert_eq!(shown(&d), 2);
    d.press('2' as u32, ALT, None);
    assert_eq!(shown(&d), 1);
    // Held, it is one tab, not many; past the last nothing happens.
    d.stroke(Stroke::Repeat, 't' as u32, CTRL_SHIFT, None);
    d.press('9' as u32, ALT, None);
    assert_eq!((d.app.tab_names().len(), shown(&d)), (3, 1));
    assert!(!d.screen().contains("^["), "none of it was typed");
    // The one after it shows, or the one before the last.
    let ids: Vec<u32> = d.app.tab_names().iter().map(|t| t.0).collect();
    for left in [vec![ids[0], ids[2]], vec![ids[0]]] {
        d.press('w' as u32, CTRL_SHIFT, None);
        let now: Vec<u32> = d.app.tab_names().iter().map(|t| t.0).collect();
        assert_eq!(now, left);
    }
    d.asked.clear();
    d.press('w' as u32, CTRL_SHIFT, None);
    assert!(d.asked.contains(&Asked::Quit), "the last takes the window");
}

/// What does not show is read all the same, and an end there is only a tab's.
#[test]
fn a_tab_behind_goes_on() {
    let mut d =
        desk("if [ -e two ]; then exec sleep 600; fi; : > two; read x; echo got $x; read x");
    d.until(|d| d.dir.0.join("two").exists());
    d.app.shell().unwrap().send(b"it\r");
    d.click(Do::NewTab);
    for _ in 0..60 {
        d.shell_printed();
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(!d.screen().contains("got"));
    d.click(Do::Tab(0));
    d.until_text("got it");
    d.app.shell().unwrap().send(b"\r");
    d.click(Do::Tab(1));
    std::thread::sleep(Duration::from_millis(200));
    d.shell_printed();
    assert!(d.app.shell().is_some() && d.app.pill_text().is_none());
    d.click(Do::Tab(0));
    d.until(|d| d.app.shell().is_none());
    assert_eq!(d.app.pill_text().as_deref(), Some("The shell has ended"));
    d.asked.clear();
    d.key(Key::Escape);
    d.press('w' as u32, CTRL_SHIFT, None);
    assert_eq!(d.app.tab_names().len(), 1);
    assert!(!d.asked.contains(&Asked::Quit));
}

#[test]
fn closing_a_tab_names_what_would_stop() {
    let mut d = desk("set -m; sleep 600; echo never");
    d.close_until("sleep is still running and will be stopped.");
    assert_eq!(d.names(), ["[sleep]"]);
    d.key(Key::Escape);
    d.click(Do::NewTab);
    d.close_until("sleep and sleep are still running and will be stopped.");
    assert_eq!(d.app.asked().unwrap().0, "Close this window?");
    d.key(Key::Escape);
    // Another tab than the one that shows: it is brought to the front, and asked about.
    let ids = d.app.tab_names();
    assert!(ids[1].2);
    let tab = d.app.control(Do::Tab(ids[0].0)).unwrap();
    let r = d.app.ui.tree().get(tab).unwrap().rect();
    d.pointer(Pointer::Motion {
        x: f64::from(r.x + 30),
        y: 17.0,
    });
    d.click(Do::CloseTab(ids[0].0));
    assert!(d.app.tab_names()[0].2);
    let (title, about) = d.app.asked().unwrap();
    assert_eq!(title, "Close this tab?");
    assert_eq!(about, "sleep is still running and will be stopped.");
    d.asked.clear();
    d.click(Do::Yes);
    assert_eq!(d.app.tab_names().len(), 1);
    assert!(!d.asked.contains(&Asked::Quit));
}

/// Only what shows may put something on the clipboard.
#[test]
fn a_tab_behind_copies_nothing() {
    let copy = "printf '\\033]52;c;aGk=\\007done'";
    let mut d = desk(&format!("read x; {copy}; read x"));
    d.app.shell().unwrap().send(b"\r");
    d.click(Do::NewTab);
    d.asked.clear();
    for _ in 0..60 {
        d.shell_printed();
        std::thread::sleep(Duration::from_millis(5));
    }
    d.click(Do::Tab(0));
    d.until_text("done");
    assert!(!d.asked.iter().any(|a| matches!(a, Asked::Clipboard(_))));
    d.click(Do::Tab(1));
    d.app.shell().unwrap().send(b"\r");
    d.until_text("done");
    assert!(d.asked.contains(&Asked::Clipboard(b"hi".to_vec())));
}

#[test]
fn searching_goes_back_from_the_last_place() {
    let mut d = quiet();
    for i in 0..200 {
        d.app.engine().read(format!("line {i}\r\n").as_bytes());
    }
    d.press('f' as u32, CTRL_SHIFT, None);
    assert_eq!(d.app.search_count().as_deref(), Some(""));
    d.enter("line 1");
    // 1, 10 to 19 and 100 to 199.
    assert_eq!(d.app.search_count().as_deref(), Some("111 of 111"));
    d.key(Key::Enter);
    assert_eq!(d.app.search_count().as_deref(), Some("110 of 111"));
    d.press(
        0xFF0D,
        Modifiers {
            shift: true,
            ..NONE
        },
        Some(Input::Key(Key::Enter)),
    );
    d.click(Do::Found { up: false });
    assert_eq!(d.app.search_count().as_deref(), Some("1 of 111"), "round");
    d.now += Duration::from_secs(1);
    assert!(d.screen().contains("line 1\n"), "it is in view");
    // More is printed: the same place.
    d.app.engine().read(b"line 1\r\n");
    std::thread::sleep(Duration::from_millis(150));
    d.click(Do::Found { up: false });
    assert_eq!(d.app.search_count().as_deref(), Some("2 of 112"));
    d.enter("x");
    assert_eq!(d.app.search_count().as_deref(), Some("None"));
    d.key(Key::Enter);
    d.key(Key::Escape);
    assert_eq!(d.app.search_count(), None);
    assert!(d.app.control(Do::SearchField).is_none());
}

#[test]
fn what_is_searched_for_is_not_typed() {
    let mut d = desk("stty raw -echo; printf ready; exec cat -v");
    d.until_text("ready");
    d.press('f' as u32, CTRL_SHIFT, None);
    d.enter("secret");
    d.key(Key::Escape);
    d.typed("z");
    d.until_text("z");
    assert_eq!(d.screen().lines().next(), Some("readyz"));
}

#[test]
fn a_link_opens_only_with_ctrl_and_a_click() {
    let mut d = quiet();
    let (dir, started) = d.openers();
    std::fs::write(dir.join("a.rs"), "").unwrap();
    d.front(Front {
        place: Some(dir.clone()),
        ..folder()
    });
    d.app.engine().read(
        b"a.rs:57:9 gone.rs https://a.dk/x\r\n\x1b]8;;https://bad.dk\x1b\\good.dk\x1b]8;;\x1b\\ .",
    );
    let (x, y) = d.cell(2, 0);
    d.click_at(x, y);
    d.event(Event::Woken { tag: 2 });
    assert!(d.app.link_words().is_none(), "without Ctrl there are none");
    d.point_with_ctrl(x, y);
    assert_eq!(
        d.app.link_words().as_deref(),
        Some("Ctrl and click opens it in Text Editor, line 57")
    );
    d.asked.clear();
    // Let go somewhere else: nothing.
    let away = d.cell(40, 4);
    d.pointer(Pointer::Press { x, y });
    d.pointer(Pointer::Motion {
        x: away.0,
        y: away.1,
    });
    d.pointer(Pointer::Release {
        x: away.0,
        y: away.1,
    });
    assert!(!d.asked.iter().any(|a| matches!(a, Asked::InTextEditor(..))));
    d.point_with_ctrl(x, y);
    d.pointer(Pointer::Press { x, y });
    d.pointer(Pointer::Release { x, y });
    let file = dir.join("a.rs").to_str().unwrap().to_owned();
    assert!(d.asked.contains(&Asked::InTextEditor(file, 57, 9)));
    // The real address shows, whatever the text says, and the browser gets it.
    let (x, y) = d.cell(2, 1);
    d.point_with_ctrl(x, y);
    assert_eq!(d.app.link_words().as_deref(), Some("https://bad.dk"));
    d.pointer(Pointer::Press { x, y });
    d.pointer(Pointer::Release { x, y });
    assert!(d.asked.contains(&Asked::Token(1)));
    assert!(started.lock().unwrap().is_empty());
    d.event(Event::Token {
        tag: 1,
        token: "t".into(),
    });
    let start = Instant::now();
    while started.lock().unwrap().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(started.lock().unwrap()[0].1, "https://bad.dk");
    // Ctrl let go: nothing is marked.
    d.stroke(Stroke::Release, 0xFFE3, NONE, None);
    assert!(d.app.link_words().is_none());
}

/// The way without a mouse: search for it, then Ctrl+Enter.
#[test]
fn the_keyboard_opens_the_link_that_was_found() {
    let mut d = quiet();
    let (dir, _) = d.openers();
    std::fs::write(dir.join("a.rs"), "").unwrap();
    d.front(Front {
        place: Some(dir),
        ..folder()
    });
    d.app.engine().read(b"see a.rs:5 now");
    d.press('f' as u32, CTRL_SHIFT, None);
    d.enter("rs:");
    d.press(0xFF0D, CTRL, Some(Input::Key(Key::Enter)));
    d.until(|d| {
        d.event(Event::Woken { tag: 2 });
        let opened = |a: &Asked| matches!(a, Asked::InTextEditor(_, 5, 0));
        d.asked.iter().any(opened)
    });
}

#[test]
fn a_dropped_file_is_typed_with_quotes_and_no_enter() {
    let mut d = desk("stty raw -echo; printf ready; exec cat -v");
    d.until_text("ready");
    let surface = d.app.surface().unwrap();
    let dropped = |d: &mut Desk, uris: &str| {
        d.event(Event::Dropped {
            surface,
            x: 100.0,
            y: 100.0,
            action: sash_ui::app::DropAction::Copy,
            data: Some(Received {
                mime: "text/uri-list".into(),
                bytes: uris.as_bytes().to_vec(),
            }),
        });
    };
    dropped(&mut d, "file:///a%20b\r\nfile:///c\r\n");
    d.until_text("ready'/a b' /c");
    // A name that would end the line is not typed.
    dropped(&mut d, "file:///x%0Aid\r\n");
    assert_eq!(d.app.pill_text().as_deref(), Some("This cannot be typed"));
    d.typed("z");
    d.until_text("/c z");
}

#[path = "../../sash-ui/tests/support/gliding.rs"]
mod gliding;

/// A window with lines to look back at, at the first of them.
fn long(kept: &std::cell::RefCell<Vec<Scratch>>, size: (i32, i32)) -> gliding::Window<TerminalApp> {
    let mut d = quiet();
    let surface = d.app.surface().unwrap();
    d.event(Event::Configured {
        surface,
        size: (size.0 as u32, size.1 as u32),
    });
    for i in 0..2000 {
        let line = format!(
            "line {i} \x1b[3{}mof the made up output\x1b[0m\r\n",
            i % 7 + 1
        );
        d.app.engine().read(line.as_bytes());
    }
    d.app.engine().scroll(5000);
    d.app.refresh_now();
    kept.borrow_mut().push(d.dir);
    gliding::Window::new(d.app, surface, size)
}

/// Smooth scrolling (owner, 2026-12-26): the history glides, by whole lines at rest.
#[test]
fn the_history_glides() {
    let kept = std::cell::RefCell::default();
    let make = || long(&kept, (WINDOW.0 as i32, WINDOW.1 as i32));
    gliding::glides_as_it_jumps("terminal", make, (300.0, 200.0), 4);
}

/// A press on the way stops on a whole line, with the line seen under the pointer.
#[test]
fn a_press_on_the_way_selects_the_line_seen() {
    use alacritty_terminal::grid::Dimensions;
    let kept = std::cell::RefCell::default();
    for ms in [4, 8, 16, 28, 40, 60, 90] {
        for y in [200.0, 206.0, 211.0, 215.0] {
            let _on = gliding::Smooth::on();
            let mut w = long(&kept, (WINDOW.0 as i32, WINDOW.1 as i32));
            w.point((100.0, y));
            w.wheel(110.0);
            assert_eq!(
                w.app.engine().back(),
                w.app.engine().term().history_size() - 6
            );
            w.frame(Duration::from_millis(ms));
            let seen = w.picture();
            let press = |w: &mut gliding::Window<TerminalApp>| {
                w.input(Input::Pointer(Pointer::Press { x: 100.0, y }));
                w.input(Input::Pointer(Pointer::Release { x: 100.0, y }));
            };
            press(&mut w);
            assert!(!w.app.gliding());
            let now = w.picture();
            // The strip of the line at the pointer, wherever in it that is: its text is
            // found in what was seen within a line's height.
            let row = |p: &[u8], y: i32| {
                let at = ((y as u32 * w.size.0 + 13) * 4) as usize;
                p[at..at + 4 * 8 * 9].to_vec()
            };
            let ink = |r: Vec<u8>| {
                r.as_chunks::<4>()
                    .0
                    .iter()
                    .map(|p| p[1] > 128)
                    .collect::<Vec<_>>()
            };
            let same = |by: i32| {
                (-4..4).all(|i| ink(row(&now, y as i32 + i)) == ink(row(&seen, y as i32 + i - by)))
            };
            assert!((-17..=17).any(same), "{ms} ms, {y}");
            press(&mut w);
            press(&mut w);
            let line = w.app.engine().selected().unwrap();
            assert!(line.starts_with("line "), "{ms} ms, {y}");
        }
    }
}

/// Typing, a full-screen program and the setting end it at once.
#[test]
fn typing_ends_the_glide() {
    let _on = gliding::Smooth::on();
    let mut d = quiet();
    for i in 0..200 {
        d.app.engine().read(format!("line {i}\r\n").as_bytes());
    }
    d.pointer(Pointer::Motion { x: 200.0, y: 200.0 });
    d.pointer(Pointer::Scroll { dy: -55.0 });
    assert!(d.app.gliding());
    assert_eq!(d.app.engine().back(), 3, "the engine is there at once");
    d.typed("x");
    assert!(!d.app.gliding());
    assert_eq!(d.app.engine().back(), 0);
    d.pointer(Pointer::Scroll { dy: -55.0 });
    assert!(d.app.gliding());
    d.app.engine().read(b"\x1b[?1049h");
    d.app.refresh_now();
    assert!(!d.app.gliding());
}

/// Measurement only (--release --ignored --nocapture).
#[test]
#[ignore = "a measurement"]
fn glide_speed() {
    let kept = std::cell::RefCell::default();
    for size in gliding::SIZES {
        let mut w = long(&kept, size);
        gliding::measure("Terminal", &mut w, (300.0, 200.0));
    }
}

/// What tabs that print without a pause cost the one that shows (release, `--ignored
/// --nocapture`): the longest the window is away from its keys.
#[test]
#[ignore = "a measurement"]
fn tabs_behind_measured() {
    for behind in [0, 1, 8, 33] {
        let mut d =
            desk("if [ -e go ]; then exec yes some words that are printed; fi; exec sleep 600");
        std::thread::sleep(Duration::from_millis(200));
        std::fs::write(d.dir.0.join("go"), "").unwrap();
        for _ in 0..behind {
            d.click(Do::NewTab);
        }
        d.press('1' as u32, ALT, None);
        std::thread::sleep(Duration::from_millis(300));
        let mut times: Vec<u128> = (0..2000)
            .map(|_| {
                let t = Instant::now();
                d.shell_printed();
                t.elapsed().as_micros()
            })
            .collect();
        times.sort_unstable();
        let of = |p: usize| times[times.len() * p / 100];
        println!("{behind} behind: {}/{}/{} us", of(50), of(95), of(99));
    }
}
