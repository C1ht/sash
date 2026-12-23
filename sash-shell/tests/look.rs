// SPDX-License-Identifier: Apache-2.0

//! The dock as drawn (CPU, deterministic: a fixed clock, the built-in glyphs): a
//! golden image, SASH_UI_BLESS=1 writes it (looked at before keeping).

use std::{cell::RefCell, collections::HashMap, rc::Rc};

use sash_shell::{
    apps::Apps,
    clock::Local,
    desktop,
    dock::{self, Dock, Win},
};
use sash_ui::{Canvas, Rect, View, icon::IconLoader, theme::Theme};

fn apps() -> Apps {
    let entry = |id: &str, name: &str| {
        let text = format!("[Desktop Entry]\nType=Application\nName={name}\nExec=/bin/true\n");
        desktop::parse(text.as_bytes(), id, "", None).expect("entry")
    };
    Apps::from_entries(vec![
        entry("foot.desktop", "Terminal"),
        entry("firefox.desktop", "Browser"),
        entry("org.gnome.Nautilus.desktop", "Files"),
    ])
}

fn win(identifier: &str, app_id: &str, state: u32) -> Win {
    Win {
        identifier: identifier.into(),
        title: identifier.into(),
        app_id: app_id.into(),
        state,
        focused_at: 0,
        workspace: 0,
    }
}

/// The fixture icon theme (sash-ui/tests/fixtures/icons): goldens never read the
/// host's icon themes.
fn fixture_icons() -> IconLoader {
    let root =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../sash-ui/tests/fixtures/icons");
    IconLoader::new(vec![root], Vec::new(), "hicolor", false)
}

fn golden(name: &str, pixels: &[u8], w: u32, h: u32) {
    let path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    if std::env::var_os("SASH_UI_BLESS").is_some() {
        let file = std::fs::File::create(&path).expect("golden file");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("png header");
        writer.write_image_data(pixels).expect("png data");
        return;
    }
    let decoder = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(&path).expect("golden missing (SASH_UI_BLESS=1 writes it)"),
    ));
    let mut reader = decoder.read_info().expect("png");
    let mut data = vec![0; reader.output_buffer_size().expect("png size")];
    let info = reader.next_frame(&mut data).expect("png frame");
    assert_eq!((info.width, info.height), (w, h), "{name}: size");
    // As sash-ui's goldens: within 2 on all but 0.5% of the pixels, none beyond 32.
    let mut off = 0usize;
    let mut worst = 0u8;
    for (a, b) in pixels.chunks(4).zip(data.chunks(4)) {
        let d = a
            .iter()
            .zip(b)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0);
        off += usize::from(d > 2);
        worst = worst.max(d);
    }
    assert!(
        off <= (w * h) as usize / 200 && worst <= 32,
        "{name}: {off} off, worst {worst}"
    );
}

#[test]
fn the_dock() {
    use sash_shell::status::{Network, Power, Status, Volume};
    let apps = apps();
    let loader = Rc::new(RefCell::new(fixture_icons()));
    let mut dock = Dock::new(Theme::dark(), loader, dock::Side::Bottom);
    let mut windows = HashMap::new();
    // The terminal focused, the browser running, a minimized window of Files.
    windows.insert(1, win("t", "foot", dock::FOCUSED));
    windows.insert(2, win("b", "firefox", 0));
    windows.insert(3, win("f", "org.gnome.Nautilus", dock::MINIMIZED));
    let clock = Local {
        hour: 14,
        minute: 32,
        second: 0,
        weekday: 6,
        day: 7,
        month: 10,
        year: 2026,
    };
    dock.update(&apps, &windows, false, Some(clock));
    // The status button (the bottom dock close-up 10): on Wi-Fi, on battery.
    dock.set_status(Status {
        network: Network::Wifi(62),
        volume: Some(Volume {
            percent: 70,
            muted: false,
        }),
        power: Power::Battery {
            percent: 76,
            charging: false,
        },
    });
    let w = dock.width();
    let h = dock::HEIGHT as u32;
    View::configure(&mut dock.ui, (w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    dock.ui.draw(&mut canvas);
    golden("dock-dark-x1", &pixels, w, h);
    // A click on the status button asks for quick settings over it.
    let want = sash_ui::Text::from(dock.status().name());
    let r = dock
        .ui
        .semantics()
        .into_iter()
        .find(|s| s.name == Some(&want) && s.focusable)
        .map(|s| s.rect)
        .expect("the status button");
    let (x, y) = (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2));
    for input in [
        sash_ui::Input::Pointer(sash_ui::input::Pointer::Motion { x, y }),
        sash_ui::Input::Pointer(sash_ui::input::Pointer::Press { x, y }),
        sash_ui::Input::Pointer(sash_ui::input::Pointer::Release { x, y }),
    ] {
        View::input(&mut dock.ui, input, std::time::Duration::ZERO);
    }
    assert_eq!(dock.take_events(), [dock::DockEvent::QuickSettings(r)]);
}

/// The status button's cases from the bottom dock close-up 10, at 3x, dark and light:
/// on Wi-Fi on battery; wired and charging; a desktop (the plug); offline, muted and a
/// low battery (red); then a weak Wi-Fi and a low volume; the last one while quick
/// settings is open (the 12% fill). Its name says what it shows.
#[test]
fn the_status_button() {
    use sash_shell::status::{Network, Power, Status, Volume};
    let cases = [
        Status {
            network: Network::Wifi(90),
            volume: Some(Volume {
                percent: 80,
                muted: false,
            }),
            power: Power::Battery {
                percent: 76,
                charging: false,
            },
        },
        Status {
            network: Network::Wired,
            volume: Some(Volume {
                percent: 80,
                muted: false,
            }),
            power: Power::Battery {
                percent: 40,
                charging: true,
            },
        },
        Status {
            network: Network::Wired,
            volume: Some(Volume {
                percent: 80,
                muted: false,
            }),
            power: Power::Mains,
        },
        Status {
            network: Network::Offline,
            volume: Some(Volume {
                percent: 80,
                muted: true,
            }),
            power: Power::Battery {
                percent: 9,
                charging: false,
            },
        },
        Status {
            network: Network::Wifi(20),
            volume: Some(Volume {
                percent: 20,
                muted: false,
            }),
            power: Power::Battery {
                percent: 100,
                charging: false,
            },
        },
    ];
    for (name, theme) in [
        ("status-button-dark-x3", Theme::dark()),
        (
            "status-button-light-x3",
            Theme::with(sash_theme::Mode::Light, sash_theme::Accent::Teal),
        ),
    ] {
        let mut strip = Vec::new();
        let mut w = 0;
        let mut h = 0;
        for (i, status) in cases.iter().enumerate() {
            let loader = Rc::new(RefCell::new(fixture_icons()));
            let mut dock = Dock::new(theme, loader, dock::Side::Bottom);
            dock.update(&apps(), &HashMap::new(), false, None);
            dock.set_status(*status);
            dock.set_quick_open(i == cases.len() - 1);
            let (dw, dh) = (dock.width(), dock::HEIGHT as u32);
            View::configure(&mut dock.ui, (dw, dh));
            let want = sash_ui::Text::from(status.name());
            let button = dock
                .ui
                .semantics()
                .into_iter()
                .find(|s| s.name == Some(&want) && s.focusable)
                .map(|s| s.rect)
                .expect("the status button, named for what it shows");
            // The dock drawn at 3x, then the button's square cut out of it.
            dock.ui.set_scale(3.0);
            let (pw, ph) = (dw * 3, dh * 3);
            View::configure(&mut dock.ui, (pw, ph));
            let mut pixels = vec![0u8; (pw * ph * 4) as usize];
            let mut canvas =
                Canvas::new(&mut pixels, pw, ph, Rect::new(0, 0, pw as i32, ph as i32))
                    .expect("canvas")
                    .with_scale(3.0);
            dock.ui.draw(&mut canvas);
            let r = button;
            let side = (r.w * 3) as u32;
            let rows: Vec<Vec<u8>> = (0..side)
                .map(|y| {
                    let start = (((r.y * 3) as u32 + y) * pw + (r.x * 3) as u32) as usize * 4;
                    pixels[start..start + side as usize * 4].to_vec()
                })
                .collect();
            strip.push(rows);
            w += side;
            h = side;
        }
        let mut pixels = Vec::with_capacity((w * h * 4) as usize);
        for y in 0..h as usize {
            for rows in &strip {
                pixels.extend_from_slice(&rows[y]);
            }
        }
        golden(name, &pixels, w, h);
    }
}

/// The dock with workspaces (owner, 2026-12-16; step W2, PROPOSAL values): three in
/// use with the second shown, and the empty one at the end as +; the terminal focused
/// here, the browser only on workspace 3 (the hollow dot), a minimized Files window.
/// Dark and light; a side dock stacks the chips.
#[test]
fn the_dock_with_workspaces() {
    let apps = apps();
    let mut windows = HashMap::new();
    windows.insert(
        1,
        Win {
            workspace: 1,
            ..win("t", "foot", dock::FOCUSED)
        },
    );
    windows.insert(
        2,
        Win {
            workspace: 2,
            ..win("b", "firefox", 0)
        },
    );
    windows.insert(3, win("f", "org.gnome.Nautilus", dock::MINIMIZED));
    let clock = Local {
        hour: 14,
        minute: 32,
        second: 0,
        weekday: 6,
        day: 7,
        month: 10,
        year: 2026,
    };
    for (name, theme) in [
        ("dock-workspaces-dark-x1", Theme::dark()),
        ("dock-workspaces-light-x1", Theme::light()),
    ] {
        let loader = Rc::new(RefCell::new(fixture_icons()));
        let mut dock = Dock::new(theme, loader, dock::Side::Bottom);
        dock.set_workspaces(4, 1);
        dock.update(&apps, &windows, false, Some(clock));
        assert_eq!(
            dock.workspace_chips(),
            [(0, false), (1, true), (2, false), (3, false)]
        );
        assert!(dock.ui.issues().is_empty(), "every chip is named");
        let w = dock.width();
        let h = dock::HEIGHT as u32;
        View::configure(&mut dock.ui, (w, h));
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
        dock.ui.draw(&mut canvas);
        golden(name, &pixels, w, h);
        // A click on chip 3 asks for workspace 3.
        let r = dock.workspace_rect(2).expect("chip 3");
        let (x, y) = (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2));
        for input in [
            sash_ui::Input::Pointer(sash_ui::input::Pointer::Motion { x, y }),
            sash_ui::Input::Pointer(sash_ui::input::Pointer::Press { x, y }),
            sash_ui::Input::Pointer(sash_ui::input::Pointer::Release { x, y }),
        ] {
            View::input(&mut dock.ui, input, std::time::Duration::ZERO);
        }
        assert_eq!(dock.take_events(), [dock::DockEvent::Workspace(2)]);
    }
    // The empty one at the end shown: its number, no +.
    let loader = Rc::new(RefCell::new(fixture_icons()));
    let mut dock = Dock::new(Theme::dark(), loader, dock::Side::Left);
    dock.set_workspaces(3, 2);
    dock.update(&apps, &windows, false, Some(clock));
    assert_eq!(dock.workspace_chips(), [(0, false), (1, false), (2, true)]);
    let (w, h) = dock.size();
    View::configure(&mut dock.ui, (w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    dock.ui.draw(&mut canvas);
    golden("dock-workspaces-left-dark-x1", &pixels, w, h);
}

/// A second monitor's dock (multi-monitor M1.8b): made from the primary's (the same
/// pins), no tray, its own monitor's workspaces (two, the first shown), and every
/// monitor's windows: the terminal focused on the primary (the pill), the browser
/// shown on its own monitor (the dot, though its workspace number is not this dock's
/// shown one), a Files window on a hidden workspace (the hollow dot). At scale 1.5, as
/// on the harness' second output.
#[test]
fn a_second_monitors_dock() {
    let apps = apps();
    let mut windows = HashMap::new();
    windows.insert(1, win("t", "foot", dock::FOCUSED));
    windows.insert(
        2,
        Win {
            workspace: 1,
            ..win("b", "firefox", 0)
        },
    );
    windows.insert(
        3,
        Win {
            workspace: 1,
            ..win("f", "org.gnome.Nautilus", 0)
        },
    );
    let clock = Local {
        hour: 14,
        minute: 32,
        second: 0,
        weekday: 6,
        day: 7,
        month: 10,
        year: 2026,
    };
    let loader = Rc::new(RefCell::new(fixture_icons()));
    let primary = Dock::new(Theme::dark(), loader, dock::Side::Bottom);
    let mut dock = primary.remade(dock::Side::Bottom, primary.icon());
    dock.set_tray_shown(false);
    dock.set_workspaces(2, 0);
    // Shown on their own monitors' shown workspaces: the terminal and the browser;
    // Files is not (the hollow dot).
    dock.set_shown_windows(Some(["t".to_owned(), "b".to_owned()].into_iter().collect()));
    dock.update(&apps, &windows, false, Some(clock));
    assert_eq!(dock.workspace_chips(), [(0, true), (1, false)]);
    assert!(dock.ui.issues().is_empty(), "every control is named");
    let (w, h) = dock.size();
    dock.ui.set_scale(1.5);
    let (pw, ph) = (
        (f64::from(w) * 1.5).round() as u32,
        (f64::from(h) * 1.5).round() as u32,
    );
    View::configure(&mut dock.ui, (pw, ph));
    let mut pixels = vec![0u8; (pw * ph * 4) as usize];
    let mut canvas = Canvas::new(&mut pixels, pw, ph, Rect::new(0, 0, pw as i32, ph as i32))
        .expect("canvas")
        .with_scale(1.5);
    dock.ui.draw(&mut canvas);
    golden("dock-second-dark-x1.5", &pixels, pw, ph);
}

/// The workspace switcher's panel (the owner's mockup 31; step W3): three workspaces
/// on a 5120 x 1440 screen, the second selected, the first where you are; the last one
/// empty ("New workspace"). Dark and light at 1, dark at 2. Drawn over nothing; sash-wm
/// draws the windows into the cards.
#[test]
fn the_workspace_switcher() {
    use sash_shell::workspace_switcher::{Card, Panel};
    let cards = || {
        vec![
            Card {
                apps: vec!["Terminal".into(), "Files".into()],
            },
            Card {
                apps: vec![
                    "Browser".into(),
                    "Mail".into(),
                    "Music".into(),
                    "Calendar".into(),
                ],
            },
            Card::default(),
        ]
    };
    let draw = |theme: Theme, scale: f32| {
        let mut panel = Panel::new(theme, true, cards(), 0, 1, true, (5120, 1440), 5120);
        assert!(panel.ui.issues().is_empty(), "every control is named");
        let (w, h) = panel.size();
        let (pw, ph) = (
            (w as f32 * scale).round() as u32,
            (h as f32 * scale).round() as u32,
        );
        panel.ui.set_scale(scale);
        View::configure(&mut panel.ui, (pw, ph));
        let mut pixels = vec![0u8; (pw * ph * 4) as usize];
        let mut canvas = Canvas::new(&mut pixels, pw, ph, Rect::new(0, 0, pw as i32, ph as i32))
            .expect("canvas")
            .with_scale(scale);
        panel.ui.draw(&mut canvas);
        (pixels, pw, ph)
    };
    let (dark, w, h) = draw(Theme::dark(), 1.0);
    assert_eq!((w, h), (2 * 21 + 3 * 393 + 2 * 8, 2 * 21 + 16 + 106 + 31));
    golden("workspace-switcher-dark-x1", &dark, w, h);
    let (light, w, h) = draw(Theme::light(), 1.0);
    golden("workspace-switcher-light-x1", &light, w, h);
    let (pixels, w, h) = draw(Theme::dark(), 2.0);
    golden("workspace-switcher-dark-x2", &pixels, w, h);
}

/// The dock at the smallest and the largest icon size (`dock.icon_size`; owner,
/// 2026-12-16): the tiles, the thickness and the indicators follow the icons; the right
/// zone (tray, glyphs, clock) keeps its size.
#[test]
fn the_dock_at_other_icon_sizes() {
    let apps = apps();
    let mut windows = HashMap::new();
    windows.insert(1, win("t", "foot", dock::FOCUSED));
    windows.insert(2, win("b", "firefox", 0));
    windows.insert(3, win("f", "org.gnome.Nautilus", dock::MINIMIZED));
    let clock = Local {
        hour: 14,
        minute: 32,
        second: 0,
        weekday: 6,
        day: 7,
        month: 10,
        year: 2026,
    };
    for icon in [34, 89] {
        let loader = Rc::new(RefCell::new(fixture_icons()));
        let mut dock = Dock::sized(Theme::dark(), loader, dock::Side::Bottom, icon);
        dock.update(&apps, &windows, false, Some(clock));
        let (w, h) = dock.size();
        assert_eq!(h, dock::height(icon) as u32);
        View::configure(&mut dock.ui, (w, h));
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
        dock.ui.draw(&mut canvas);
        golden(&format!("dock-{icon}-dark-x1"), &pixels, w, h);
    }
}

#[test]
fn the_launcher() {
    use sash_shell::{launcher::Launcher, recent_files};
    let apps = apps();
    // The made-up icon theme and types of the desktop's goldens: the recent files'
    // type icons never depend on the host's.
    let fixtures = std::env::temp_dir().join(format!("sash-launcher-look-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&fixtures);
    let (loader, mime) = desktop_fixtures(&fixtures);
    let loader = Rc::new(RefCell::new(loader));
    let mut launcher = Launcher::new(Theme::dark(), loader);
    launcher.set_mime(mime);
    // A made-up account and made-up files (never the machine's own): used on 1 Nov
    // and 20 Oct 2026 at noon UTC, so their dates hold in any zone.
    launcher.set_account("Alex Doe");
    let xbel = r#"<xbel>
<bookmark href="file:///home/alex/Documents/Plan.txt" visited="2026-11-01T12:00:00Z"><mime:mime-type type="text/plain"/></bookmark>
<bookmark href="file:///home/alex/Pictures/Harbour.png" visited="2026-10-20T12:00:00Z"><mime:mime-type type="image/png"/></bookmark>
<bookmark href="file:///home/alex/Downloads/report.pdf" visited="2026-10-19T12:00:00Z"><mime:mime-type type="application/pdf"/></bookmark>
</xbel>"#;
    let files = recent_files::parse(xbel)
        .into_iter()
        .enumerate()
        // The last one has no app that opens it (drawn as unavailable).
        .map(|(i, f)| (f, (i < 2).then_some(0)))
        .collect();
    launcher.reset(&apps, files);
    let (w, h) = (
        sash_shell::launcher::WIDTH as u32,
        sash_shell::launcher::HEIGHT as u32,
    );
    View::configure(&mut launcher.ui, (w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    launcher.ui.draw(&mut canvas);
    golden("launcher-dark-x1", &pixels, w, h);
    launcher.ui.set_theme(Theme::light());
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    launcher.ui.draw(&mut canvas);
    golden("launcher-light-x1", &pixels, w, h);
    // Down from the search field: the first pinned app selected (the focus ring, once
    // its glide has ended).
    launcher.ui.set_theme(Theme::dark());
    launcher.input(
        sash_ui::Input::Key(sash_ui::Key::Down),
        std::time::Duration::ZERO,
        &apps,
    );
    assert_eq!(launcher.handle(&apps), vec![]);
    launcher.ui.advance(std::time::Duration::from_secs(1));
    assert!(launcher_selected(&launcher, "Terminal"));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    launcher.ui.draw(&mut canvas);
    golden("launcher-selected-dark-x1", &pixels, w, h);
    let _ = std::fs::remove_dir_all(&fixtures);
}

/// Your picture in the launcher's footer (owner, 2026-12-19): set, it fills the avatar
/// (no initials); reset, the footer is drawn as it is with no picture. A golden of the
/// footer with the picture (the default is in launcher-dark-x1).
#[test]
fn the_launcher_with_your_picture() {
    use sash_shell::launcher::Launcher;
    let apps = apps();
    let fixtures = std::env::temp_dir().join(format!("sash-launcher-face-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&fixtures);
    // No recent files: the MIME database is never read.
    let (loader, _) = desktop_fixtures(&fixtures);
    let loader = Rc::new(RefCell::new(loader));
    let (w, h) = (
        sash_shell::launcher::WIDTH as u32,
        sash_shell::launcher::HEIGHT as u32,
    );
    // The footer: the bottom 89 rows.
    let footer = |launcher: &mut Launcher| {
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
        launcher.ui.draw(&mut canvas);
        pixels[((h - 89) * w * 4) as usize..].to_vec()
    };
    let made = |picture: bool| {
        let mut launcher = Launcher::new(Theme::dark(), loader.clone());
        launcher.set_account("Alex Doe");
        if picture {
            launcher.set_account_picture(Some(quadrant_art()));
        }
        launcher.reset(&apps, Vec::new());
        View::configure(&mut launcher.ui, (w, h));
        launcher
    };
    let mut launcher = made(true);
    assert!(launcher.shows_account_picture());
    let with = footer(&mut launcher);
    golden("launcher-picture-dark-x1", &with, w, 89);
    // Reset in Settings: the initials again, as a launcher that never had a picture.
    launcher.set_account_picture(None);
    launcher.rebuild(&apps);
    assert!(!launcher.shows_account_picture());
    let reset = footer(&mut launcher);
    let plain = footer(&mut made(false));
    assert!(reset == plain, "back to the default");
    assert!(with != plain);
    let _ = std::fs::remove_dir_all(&fixtures);
}

/// A made-up picture in four colours, 256 px square (as AccountsService's are drawn).
fn quadrant_art() -> std::sync::Arc<sash_shell::system::media::Art> {
    let side = 256u32;
    let mut rgba = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let rgb = match (x < side / 2, y < side / 2) {
                (true, true) => [230, 120, 40],
                (false, true) => [40, 170, 160],
                (true, false) => [90, 60, 200],
                (false, false) => [240, 220, 80],
            };
            rgba.extend_from_slice(&[rgb[0], rgb[1], rgb[2], 255]);
        }
    }
    std::sync::Arc::new(sash_shell::system::media::Art { rgba, side })
}

/// The dock's menu on an app (owner, 2026-12-18; mockup 52), dark and light: an app
/// with one window (no Windows section), with three (window rows: the pictures sash-wm
/// draws are left clear here, a 16:9 one fitted into each slot; the pointer on the
/// second row shows its close chip; the third is minimized) and with none (Open).
#[test]
fn the_dock_menu() {
    use sash_shell::menu::Menu;
    use sash_ui::Pointer;
    let apps = apps();
    let foot = apps.pinned[0];
    let browser = apps.pinned[1];
    let a = Win {
        focused_at: 3,
        ..win("Build log", "foot", dock::FOCUSED)
    };
    let b = Win {
        focused_at: 2,
        workspace: 1,
        ..win(
            "Release notes for the dock menu, the second draft",
            "foot",
            0,
        )
    };
    let c = Win {
        focused_at: 1,
        ..win("Notes", "foot", dock::MINIMIZED)
    };
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    for (mode, theme) in [
        ("dark", Theme::dark()),
        (
            "light",
            Theme::with(sash_theme::Mode::Light, sash_theme::Accent::Teal),
        ),
    ] {
        let menus = [
            (
                "one",
                Menu::for_app(
                    theme,
                    &loader,
                    &apps,
                    foot,
                    &[&a],
                    Some((0, 2)),
                    false,
                    true,
                ),
            ),
            (
                "several",
                Menu::for_app(
                    theme,
                    &loader,
                    &apps,
                    foot,
                    &[&a, &b, &c],
                    Some((0, 2)),
                    false,
                    true,
                ),
            ),
            (
                // Several monitors (owner, 2026-12-20): a single window's menu moves it to
                // a new workspace or to display 2 or 3 (its own, display 1, left out).
                "displays",
                Menu::for_app_in(
                    theme,
                    &loader,
                    &apps,
                    foot,
                    &[&a],
                    Some((0, 2)),
                    false,
                    true,
                    Some(sash_shell::menu::Workspaces {
                        count: 2,
                        current: Some(0),
                    }),
                    &[
                        (2, sash_ui::app::OutputId(7)),
                        (3, sash_ui::app::OutputId(9)),
                    ],
                ),
            ),
            (
                "none",
                Menu::for_app(
                    theme,
                    &loader,
                    &apps,
                    browser,
                    &[],
                    Some((1, 2)),
                    false,
                    false,
                ),
            ),
        ];
        for (what, mut menu) in menus {
            let (w, h) = menu.size();
            View::configure(&mut menu.ui, (w, h));
            for (identifier, slot) in menu.previews() {
                // A 16:9 window fitted into the 89 x 55 slot: 89 x 50, centred.
                let ph = (slot.w * 9 + 8) / 16;
                let picture = Rect::new(slot.x, slot.y + (slot.h - ph) / 2, slot.w, ph);
                assert!(menu.placed(&identifier, picture));
            }
            if what == "several" {
                let row = menu.window_row_node(&b.identifier).expect("the second row");
                let r = menu.ui.drawn_rect(row).expect("laid out");
                let (x, y) = (f64::from(r.x + r.w - 20), f64::from(r.y + r.h / 2));
                View::input(
                    &mut menu.ui,
                    sash_ui::Input::Pointer(Pointer::Motion { x, y }),
                    std::time::Duration::ZERO,
                );
                menu.sync_chips(std::time::Duration::ZERO);
            }
            let mut pixels = vec![0u8; (w * h * 4) as usize];
            let mut canvas = Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32))
                .expect("canvas");
            canvas.clear();
            menu.ui.draw(&mut canvas);
            assert_eq!(menu.ui.issues(), vec![], "every row has a name");
            golden(&format!("dock-menu-{what}-{mode}-x1"), &pixels, w, h);
        }
    }
}

/// The launcher's power menu (owner, 2026-12-16; the launcher close-up 09): 208 x 191,
/// Lock and Log out, a line, Sleep, Restart and Shut down; the keyboard starts on Lock.
#[test]
fn the_power_menu() {
    use sash_shell::{
        launcher::Power,
        menu::{Action, Menu},
    };
    for (name, theme) in [
        ("power-menu-dark-x1", Theme::dark()),
        (
            "power-menu-light-x1",
            Theme::with(sash_theme::Mode::Light, sash_theme::Accent::Teal),
        ),
    ] {
        let loader = Rc::new(RefCell::new(IconLoader::system()));
        let mut menu = Menu::for_power(theme, &loader);
        assert_eq!(
            menu.actions(),
            [
                Power::Lock,
                Power::LogOut,
                Power::Suspend,
                Power::Restart,
                Power::PowerOff
            ]
            .map(Action::Power)
        );
        let (w, h) = menu.size();
        assert_eq!((w, h), (208, 191), "the mockup's size");
        View::configure(&mut menu.ui, (w, h));
        assert!(menu.ui.issues().is_empty(), "{:?}", menu.ui.issues());
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
        menu.ui.draw(&mut canvas);
        golden(name, &pixels, w, h);
        // Outside the rounded corner the surface is clear.
        assert_eq!(pixels[3], 0, "a clear corner");
        // Down moves from Lock to Log out; Enter picks it and closes the menu.
        let now = std::time::Duration::ZERO;
        menu.ui.key(sash_ui::Key::Down, now);
        menu.ui.key(sash_ui::Key::Enter, now);
        let outcome = menu.take();
        assert_eq!(outcome.actions, vec![Action::Power(Power::LogOut)]);
        assert!(outcome.close);
        // Escape closes it, doing nothing.
        menu.ui.key(sash_ui::Key::Escape, now);
        let outcome = menu.take();
        assert!(outcome.actions.is_empty() && outcome.close);
    }
}

/// The launcher's footer (the launcher close-up 09): the account and one power button,
/// which asks the shell for its menu above it; Restart and Shut down from the menu ask
/// first in the footer, with the focus on Cancel; Escape goes back.
#[test]
fn the_power_button_opens_its_menu() {
    use sash_shell::launcher::{Launcher, Power, Request};
    let apps = apps();
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut launcher = Launcher::new(Theme::dark(), loader);
    launcher.set_account("Alex Doe");
    launcher.reset(&apps, Vec::new());
    let (w, h) = (
        sash_shell::launcher::WIDTH as u32,
        sash_shell::launcher::HEIGHT as u32,
    );
    View::configure(&mut launcher.ui, (w, h));
    fn named(
        launcher: &Launcher,
        name: &'static str,
    ) -> Option<(sash_ui::NodeId, Rect, Option<bool>)> {
        let want = sash_ui::Text::from(name);
        launcher
            .ui
            .semantics()
            .into_iter()
            .find(|s| s.name == Some(&want) && s.focusable)
            .map(|s| (s.id, s.rect, s.checked))
    }
    fn texts(launcher: &Launcher) -> String {
        launcher
            .ui
            .semantics()
            .into_iter()
            .filter_map(|s| s.name.map(|n| format!("{n:?}")))
            .collect::<Vec<_>>()
            .join("|")
    }
    for gone in ["Lock", "Sleep"] {
        assert!(
            named(&launcher, gone).is_none(),
            "{gone} is in the menu now"
        );
    }
    let (power, rect, _) = named(&launcher, "Power").expect("the power button");
    assert_eq!((rect.w, rect.h), (34, 34));
    assert_eq!(rect.right(), w as i32 - 21, "at the right of the footer");
    let now = std::time::Duration::ZERO;
    launcher.ui.set_focus(Some(power));
    launcher.ui.key(sash_ui::Key::Enter, now);
    assert_eq!(launcher.handle(&apps), vec![Request::PowerMenu(rect)]);
    // While the menu is open the button says so (and is filled 12%).
    launcher.set_power_open(true, &apps);
    View::configure(&mut launcher.ui, (w, h));
    assert_eq!(named(&launcher, "Power").map(|p| p.2), Some(Some(true)));
    // Restart from the menu: the question, Cancel focused.
    launcher.ask(Power::Restart, &apps);
    View::configure(&mut launcher.ui, (w, h));
    assert!(named(&launcher, "Power").is_none(), "{}", texts(&launcher));
    let (cancel, _, _) = named(&launcher, "Cancel").expect("Cancel");
    assert!(
        launcher
            .ui
            .semantics()
            .into_iter()
            .any(|s| s.id == cancel && s.focused),
        "the focus on Cancel"
    );
    let (restart, _, _) = named(&launcher, "Restart").expect("Restart");
    launcher.ui.set_focus(Some(restart));
    launcher.ui.key(sash_ui::Key::Enter, now);
    assert_eq!(launcher.handle(&apps), vec![Request::Power(Power::Restart)]);
    // Shut down asks too; Escape goes back to the account and the power button.
    launcher.ask(Power::PowerOff, &apps);
    View::configure(&mut launcher.ui, (w, h));
    assert!(
        named(&launcher, "Shut down").is_some(),
        "{}",
        texts(&launcher)
    );
    launcher.ui.key(sash_ui::Key::Escape, now);
    assert_eq!(launcher.handle(&apps), vec![]);
    View::configure(&mut launcher.ui, (w, h));
    assert_eq!(named(&launcher, "Power").map(|p| p.2), Some(Some(false)));
}

/// The stand-in wallpaper has no visible steps: neighbours differ by at most one level
/// per channel (it was drawn in 64 px blocks once; found in the VM screenshot).
#[test]
fn the_stand_in_gradient_is_smooth() {
    let (w, h) = (640u32, 360u32);
    let (from, to) = sash_shell::wallpaper::stand_in(&sash_theme::Theme::DARK);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    sash_shell::wallpaper::draw_gradient(&mut canvas, (w, h), from, to);
    let at = |x: u32, y: u32| {
        let i = ((y * w + x) * 4) as usize;
        [pixels[i], pixels[i + 1], pixels[i + 2]]
    };
    for y in 0..h {
        for x in 1..w {
            let (a, b) = (at(x - 1, y), at(x, y));
            assert!(
                a.iter().zip(b).all(|(p, q)| p.abs_diff(q) <= 1),
                "a step at ({x}, {y})"
            );
        }
    }
    assert_ne!(at(0, 0), at(w - 1, h - 1), "a gradient, not a fill");
}

/// Draws `ui` at its size over the mockups' dark wallpaper stand-in (glass is
/// see-through: a flat ink shows what the tint does without the blur).
fn draw_over_ink(ui: &mut sash_ui::Ui, w: u32, h: u32) -> Vec<u8> {
    View::configure(ui, (w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    ui.draw(&mut canvas);
    pixels
}

#[test]
fn the_popovers() {
    use sash_shell::popover::{Popover, Quick};
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut quick = Popover::quick_settings(
        Theme::dark(),
        true,
        loader.clone(),
        Quick {
            dark: true,
            keep_awake: false,
            do_not_disturb: false,
            settings: true,
            output: None,
            input: None,
            brightness: None,
            displays: Vec::new(),
            wifi: None,
            bluetooth: None,
            floating: false,
        },
    );
    let (w, h) = quick.size();
    let pixels = draw_over_ink(&mut quick.ui, w, h);
    golden("quick-settings-dark-x1", &pixels, w, h);
    // With sound: the volume at 60% and the microphone on.
    let mut sound = Popover::quick_settings(
        Theme::dark(),
        true,
        loader.clone(),
        Quick {
            dark: true,
            keep_awake: false,
            do_not_disturb: false,
            settings: true,
            output: Some(sash_shell::system::audio::Level {
                percent: 60,
                muted: false,
            }),
            input: Some(sash_shell::system::audio::Level {
                percent: 80,
                muted: false,
            }),
            brightness: Some(75),
            displays: Vec::new(),
            // A made-up network name.
            wifi: Some(sash_shell::popover::QuickWifi {
                enabled: true,
                detail: sash_shell::popover::WifiDetail::Connected(sash_text::ClientText::from(
                    "Alex Home",
                )),
            }),
            bluetooth: Some(sash_shell::popover::QuickBluetooth {
                powered: true,
                detail: sash_shell::popover::BluetoothDetail::Device(Some(
                    sash_text::ClientText::from("Alex Headphones"),
                )),
            }),
            floating: false,
        },
    );
    // Something playing (made-up names): the Now playing card (mockup 11c).
    sound.set_media(Some(sash_shell::popover::QuickMedia {
        key: 1,
        title: sash_text::ClientText::from("Night Drive"),
        artist: sash_text::ClientText::from("Low Tide"),
        player: sash_text::ClientText::from("Music"),
        icon: None,
        art: None,
        playing: true,
        can_previous: true,
        can_next: true,
        can_play_pause: true,
    }));
    let (w, h) = sound.size();
    // The mockup: 377 x 490 shut.
    assert_eq!((w, h), (377, 490));
    let pixels = draw_over_ink(&mut sound.ui, w, h);
    golden("quick-settings-sound-dark-x1", &pixels, w, h);
    sound.ui.set_theme(Theme::light());
    let pixels = draw_over_ink(&mut sound.ui, w, h);
    golden("quick-settings-sound-light-x1", &pixels, w, h);
    // The apps' volumes open (owner, 2026-12-15): five made-up apps, three shown.
    sound.ui.set_theme(Theme::dark());
    View::configure(&mut sound.ui, (w, h));
    let chevron = sound
        .ui
        .semantics()
        .iter()
        .find(|s| matches!(s.name, Some(sash_ui::Text::Own(n)) if n == "Apps' volume"))
        .map(|s| s.id)
        .expect("the chevron");
    sound.ui.set_focus(Some(chevron));
    sound.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
    sound.handle();
    sound.ui.set_focus(None);
    let names = ["Music", "Browser", "Video call", "Game", "Podcasts"];
    sound.set_streams(
        (0..5)
            .map(|i| sash_shell::system::audio::Stream {
                id: i + 1,
                name: sash_text::ClientText::from(names[i as usize]),
                identity: Default::default(),
                level: Some(sash_shell::system::audio::Level {
                    percent: [70, 40, 100, 25, 55][i as usize],
                    muted: false,
                }),
            })
            .collect(),
        HashMap::new(),
    );
    let (aw, ah) = sound.size();
    // The mockup: 377 x 678 with five apps and the Now playing card.
    assert_eq!((aw, ah), (377, 678));
    let pixels = draw_over_ink(&mut sound.ui, aw, ah);
    golden("quick-settings-apps-dark-x1", &pixels, aw, ah);
    quick.ui.set_theme(Theme::light());
    let pixels = draw_over_ink(&mut quick.ui, w, h);
    golden("quick-settings-light-x1", &pixels, w, h);

    // Three displays (owner, 2026-12-20): the bar is the dock's display, the arrow
    // lists the others (one not read yet).
    let mut lights = Popover::quick_settings(
        Theme::dark(),
        true,
        loader.clone(),
        Quick {
            dark: true,
            keep_awake: false,
            do_not_disturb: false,
            settings: true,
            output: Some(sash_shell::system::audio::Level {
                percent: 60,
                muted: false,
            }),
            input: None,
            brightness: Some(70),
            displays: vec![
                sash_shell::popover::QuickDisplay {
                    connector: "DP-2".into(),
                    label: "Display 2, 27 inch".into(),
                    percent: Some(40),
                },
                sash_shell::popover::QuickDisplay {
                    connector: "HDMI-A-1".into(),
                    label: "Display 3".into(),
                    percent: None,
                },
            ],
            wifi: None,
            bluetooth: None,
            floating: false,
        },
    );
    let (lw, lh) = lights.size();
    let pixels = draw_over_ink(&mut lights.ui, lw, lh);
    golden("quick-settings-displays-shut-dark-x1", &pixels, lw, lh);
    View::configure(&mut lights.ui, (lw, lh));
    let arrow = lights
        .ui
        .semantics()
        .iter()
        .find(
            |s| matches!(s.name, Some(sash_ui::Text::Own(n)) if n == "Other displays' brightness"),
        )
        .map(|s| s.id)
        .expect("the displays' arrow");
    lights.ui.set_focus(Some(arrow));
    lights
        .ui
        .key(sash_ui::Key::Enter, std::time::Duration::ZERO);
    lights.handle();
    lights.ui.set_focus(None);
    let (ow, oh) = lights.size();
    assert!(oh > lh, "the list opened under the bar");
    let pixels = draw_over_ink(&mut lights.ui, ow, oh);
    golden("quick-settings-displays-dark-x1", &pixels, ow, oh);
    lights.ui.set_theme(Theme::light());
    let pixels = draw_over_ink(&mut lights.ui, ow, oh);
    golden("quick-settings-displays-light-x1", &pixels, ow, oh);

    let today = Local {
        hour: 14,
        minute: 32,
        second: 0,
        weekday: 6,
        day: 7,
        month: 10,
        year: 2026,
    };
    let mut calendar = Popover::calendar(
        Theme::dark(),
        true,
        loader,
        Some(today),
        Some("Copenhagen".into()),
        true,
    );
    let (w, h) = calendar.size();
    let pixels = draw_over_ink(&mut calendar.ui, w, h);
    golden("calendar-dark-x1", &pixels, w, h);

    // The notification list (mockup 58; made-up content): a critical system notice
    // first, a pile of two from Mail, a picture, a plain one; then Mail's group opened.
    let note =
        |id: u32, app: &str, summary: &str, body: &str, time: &str| sash_shell::popover::ListItem {
            id,
            app: sash_text::ClientText::from(app),
            summary: sash_text::ClientText::from(summary),
            body: sash_text::ClientText::from(body),
            time: Some(time.to_owned()),
            icon: sash_shell::notifications::NoteIcon::None,
            app_icon: Some(Rc::new(TestAppIcon)),
            plate: None,
            critical: false,
            entry: None,
            fresh: id >= 4,
        };
    let mut pixels = Vec::new();
    for y in 0..48u8 {
        for x in 0..48u8 {
            pixels.extend_from_slice(&[200 - x * 2, 120 + y, 90 + x, 255]);
        }
    }
    let mut picture = note(3, "Messages", "Sam Lee", "Look at this view!", "13:40");
    picture.icon = sash_shell::notifications::NoteIcon::Image {
        width: 48,
        height: 48,
        rgba: std::sync::Arc::from(pixels),
    };
    let mut critical = note(
        1,
        "Devices",
        "Backup disk was removed",
        "Files that were being copied may be incomplete.",
        "08:55",
    );
    critical.critical = true;
    critical.plate = Some(sash_ui::Symbol::Removable);
    critical.app_icon = None;
    let list = vec![
        note(
            5,
            "Mail",
            "Alex Doe",
            "Lunch at noon by the harbour? I booked a table for four, bring whoever wants \
             to come along.",
            "14:30",
        ),
        note(4, "Calendar", "Stand-up in 10 minutes", "", "14:20"),
        picture,
        note(2, "Mail", "Kim Park", "The plan, attached", "09:12"),
        critical,
    ];
    calendar.set_notes(list);
    assert!(calendar.ui.issues().is_empty(), "every control is named");
    let shots = |calendar: &mut Popover, name: &str| {
        for (theme, mode) in [(Theme::dark(), "dark"), (Theme::light(), "light")] {
            calendar.ui.set_theme(theme);
            for (scale, tag) in [(1.0f32, "x1"), (1.5, "x1.5"), (2.0, "x2")] {
                calendar.ui.set_scale(scale);
                let (w, h) = calendar.size();
                let (dw, dh) = (
                    (w as f32 * scale).round() as u32,
                    (h as f32 * scale).round() as u32,
                );
                View::configure(&mut calendar.ui, (dw, dh));
                let mut pixels = vec![0u8; (dw * dh * 4) as usize];
                let mut canvas =
                    Canvas::new(&mut pixels, dw, dh, Rect::new(0, 0, dw as i32, dh as i32))
                        .expect("canvas")
                        .with_scale(scale);
                calendar.ui.draw(&mut canvas);
                assert!(
                    calendar.ui.layout_issues().is_empty(),
                    "{name}: {:?}",
                    calendar.ui.layout_issues()
                );
                let mut out = backdrop(dw, dh);
                over(&pixels, &mut out);
                golden(&format!("{name}-{mode}-{tag}"), &out, dw, dh);
            }
        }
        calendar.ui.set_scale(1.0);
        calendar.ui.set_theme(Theme::dark());
    };
    shots(&mut calendar, "calendar-notifications");
    // Mail's group opened (its "1 more").
    let id = calendar
        .ui
        .semantics()
        .iter()
        .find(|s| matches!(&s.name, Some(sash_ui::Text::Own(n)) if n == "1 more"))
        .map(|s| s.id)
        .expect("1 more");
    calendar.ui.set_focus(Some(id));
    calendar
        .ui
        .key(sash_ui::Key::Enter, std::time::Duration::ZERO);
    calendar.handle();
    calendar.ui.focus_quietly(None);
    assert!(calendar.ui.issues().is_empty(), "every control is named");
    shots(&mut calendar, "calendar-notifications-group");
}

/// A recent file opens with its default app; one with no app is not a control; every
/// control of the launcher has a name.
#[test]
fn a_recent_file_opens_with_its_app() {
    use sash_shell::{
        launcher::{Launcher, Request},
        recent_files,
    };
    let apps = apps();
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut launcher = Launcher::new(Theme::dark(), loader);
    launcher.set_account("Alex Doe");
    let xbel = r#"<bookmark href="file:///home/alex/Documents/Plan.txt" visited="2026-11-01T12:00:00Z"><mime:mime-type type="text/plain"/></bookmark>
<bookmark href="file:///home/alex/report.pdf" visited="2026-10-19T12:00:00Z"><mime:mime-type type="application/pdf"/></bookmark>"#;
    let files = recent_files::parse(xbel)
        .into_iter()
        .enumerate()
        .map(|(i, f)| (f, (i == 0).then_some(2)))
        .collect();
    launcher.reset(&apps, files);
    View::configure(
        &mut launcher.ui,
        (
            sash_shell::launcher::WIDTH as u32,
            sash_shell::launcher::HEIGHT as u32,
        ),
    );
    assert!(
        launcher.ui.issues().is_empty(),
        "{:?}",
        launcher.ui.issues()
    );
    // (id, focusable, disabled) of the control named `name`.
    fn find(launcher: &Launcher, name: &str) -> Option<(sash_ui::NodeId, bool, bool)> {
        let want = sash_ui::Text::from(sash_text::ClientText::from(name));
        launcher
            .ui
            .semantics()
            .into_iter()
            .find(|s| s.name == Some(&want))
            .map(|s| (s.id, s.focusable, s.disabled))
    }
    let (id, focusable, disabled) = find(&launcher, "Plan.txt").expect("the Plan.txt row");
    assert!(focusable && !disabled);
    let (_, _, disabled) = find(&launcher, "report.pdf").expect("the report.pdf row");
    assert!(disabled, "no app opens it");
    launcher.ui.set_focus(Some(id));
    launcher
        .ui
        .key(sash_ui::Key::Enter, std::time::Duration::ZERO);
    assert_eq!(
        launcher.handle(&apps),
        vec![Request::OpenFile(
            std::path::PathBuf::from("/home/alex/Documents/Plan.txt"),
            2
        )]
    );
}

/// `privacy.recent_files` off (owner, 2026-12-16): the launcher shows no Recent files
/// section (no header, no rows, no "No recent files"); on again, it is back.
#[test]
fn the_recent_files_section_follows_the_privacy_setting() {
    use sash_shell::{launcher::Launcher, recent_files};
    let apps = apps();
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut launcher = Launcher::new(Theme::dark(), loader);
    launcher.set_account("Alex Doe");
    let xbel = r#"<bookmark href="file:///home/alex/Documents/Plan.txt" visited="2026-11-01T12:00:00Z"><mime:mime-type type="text/plain"/></bookmark>"#;
    let files = || -> Vec<_> {
        recent_files::parse(xbel)
            .into_iter()
            .map(|f| (f, Some(2)))
            .collect()
    };
    View::configure(
        &mut launcher.ui,
        (
            sash_shell::launcher::WIDTH as u32,
            sash_shell::launcher::HEIGHT as u32,
        ),
    );
    let texts = |launcher: &Launcher| -> String {
        launcher
            .ui
            .semantics()
            .into_iter()
            .filter_map(|s| s.name.map(|n| format!("{n:?}")))
            .collect::<Vec<_>>()
            .join("|")
    };
    let row = sash_ui::Text::from(sash_text::ClientText::from("Plan.txt"));
    let has_row = |launcher: &Launcher| {
        launcher
            .ui
            .semantics()
            .into_iter()
            .any(|s| s.name == Some(&row))
    };
    launcher.reset(&apps, files());
    assert!(launcher.recent_shown());
    assert!(has_row(&launcher), "shown: {}", texts(&launcher));
    launcher.set_recent_shown(false);
    launcher.reset(&apps, files());
    assert!(!launcher.recent_shown());
    assert!(!has_row(&launcher), "hidden");
    assert!(
        !texts(&launcher).contains("Recent files"),
        "no section: {}",
        texts(&launcher)
    );
    assert!(
        launcher.ui.issues().is_empty(),
        "{:?}",
        launcher.ui.issues()
    );
    launcher.set_recent_shown(true);
    launcher.reset(&apps, files());
    assert!(has_row(&launcher), "back");
}

/// Many made-up apps ("App 01" to "App 26"), none pinned: All apps has five rows.
fn many_apps() -> Apps {
    let entries = (1..=26)
        .map(|i| {
            let text =
                format!("[Desktop Entry]\nType=Application\nName=App {i:02}\nExec=/bin/true\n");
            desktop::parse(text.as_bytes(), &format!("app{i:02}.desktop"), "", None).expect("entry")
        })
        .collect();
    Apps::from_entries(entries)
}

/// The focusable control named `name` (an app's name, or one of the launcher's own).
fn launcher_node(launcher: &sash_shell::launcher::Launcher, name: &str) -> sash_ui::NodeId {
    let client = sash_ui::Text::from(sash_text::ClientText::from(name));
    launcher
        .ui
        .semantics()
        .into_iter()
        .find(|s| {
            s.focusable
                && (s.name == Some(&client)
                    || matches!(s.name, Some(sash_ui::Text::Own(n)) if n == name))
        })
        .map(|s| s.id)
        .unwrap_or_else(|| panic!("no control named {name}"))
}

/// Whether the control named `name` has the keyboard (as assistive technologies see
/// it, with the focus ring shown).
fn launcher_selected(launcher: &sash_shell::launcher::Launcher, name: &str) -> bool {
    let id = launcher_node(launcher, name);
    launcher.ui.focus_visible()
        && launcher
            .ui
            .semantics()
            .into_iter()
            .any(|s| s.id == id && s.focused)
}

/// The launcher by keyboard (owner, 2026-12-17): Down from the search field enters the
/// grid, the arrows move by position (rows of six), All apps scrolls to keep the
/// selected app shown, Up from the top row goes back to the field, Down past the grid
/// goes on to the footer; typing with an app selected narrows the search and selects
/// the first result; Space types; Enter opens, the Menu key opens the app's menu.
#[test]
fn the_launcher_moves_by_keyboard() {
    use sash_shell::launcher::{Launcher, Request};
    use sash_ui::{Input, Key};
    let apps = many_apps();
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut launcher = Launcher::new(Theme::dark(), loader);
    launcher.set_account("Alex Doe");
    launcher.reset(&apps, Vec::new());
    let size = (
        sash_shell::launcher::WIDTH as u32,
        sash_shell::launcher::HEIGHT as u32,
    );
    View::configure(&mut launcher.ui, size);
    let now = std::time::Duration::ZERO;
    let press = |launcher: &mut Launcher, key: Key| {
        launcher.input(Input::Key(key), now, &apps);
        let out = launcher.handle(&apps);
        View::configure(&mut launcher.ui, size);
        out
    };
    let search = "Search apps and files";
    // Nothing pinned: Down from the field goes past the empty grid to the footer.
    assert!(launcher_selected(&launcher, search));
    press(&mut launcher, Key::Down);
    assert!(launcher_selected(&launcher, "Your account"));
    press(&mut launcher, Key::Right);
    assert!(launcher_selected(&launcher, "Power"));
    // All apps (Enter on its button); Down enters the grid at the first app.
    let all = launcher_node(&launcher, "All apps");
    launcher.ui.set_focus(Some(all));
    assert_eq!(press(&mut launcher, Key::Enter), vec![]);
    assert!(launcher_selected(&launcher, "Pinned"), "the button again");
    press(&mut launcher, Key::Down);
    assert!(launcher_selected(&launcher, "App 01"));
    for (key, then) in [
        (Key::Right, "App 02"),
        (Key::Down, "App 08"),
        (Key::Left, "App 07"),
        // Left and Right stay in the row.
        (Key::Left, "App 07"),
        (Key::Up, "App 01"),
        (Key::End, "App 26"),
        (Key::Right, "App 26"),
        (Key::Home, "App 01"),
        (Key::Right, "App 02"),
        (Key::Right, "App 03"),
        (Key::Right, "App 04"),
        (Key::Right, "App 05"),
        (Key::Right, "App 06"),
        (Key::Right, "App 06"),
        (Key::Left, "App 05"),
        (Key::Home, "App 01"),
        (Key::Up, search),
        (Key::Down, "App 01"),
        // The last app is on row five: the grid scrolls to show it.
        (Key::End, "App 26"),
        (Key::Up, "App 20"),
        (Key::Right, "App 21"),
        (Key::Right, "App 22"),
        (Key::Right, "App 23"),
        // The row below is shorter: its last app.
        (Key::Down, "App 26"),
        // Below the grid: no recent files, so the footer; Up comes back to the last row.
        (Key::Down, "Your account"),
        (Key::Up, "App 25"),
        (Key::Home, "App 01"),
        (Key::PageDown, "App 19"),
        (Key::PageUp, "App 01"),
    ] {
        press(&mut launcher, key);
        assert!(launcher_selected(&launcher, then), "{key:?} to {then}");
    }
    // Enter opens the selected app; the Menu key (and Shift+F10) opens its menu.
    let first = apps.listed()[0];
    assert_eq!(
        press(&mut launcher, Key::Enter),
        vec![Request::Launch(first)]
    );
    let rect = launcher
        .ui
        .tree()
        .get(launcher_node(&launcher, "App 01"))
        .map(|n| n.rect())
        .expect("the tile");
    assert_eq!(
        press(&mut launcher, Key::Menu),
        vec![Request::Menu(first, rect)]
    );
    // Typing with an app selected: into the search, the first result selected.
    press(&mut launcher, Key::Right);
    launcher.input(Input::Text("2".into()), now, &apps);
    assert_eq!(launcher.handle(&apps), vec![]);
    View::configure(&mut launcher.ui, size);
    assert_eq!(launcher.search_text(), "2");
    // A word starting with the query ranks above one only containing it.
    assert!(launcher_selected(&launcher, "App 20"), "the first result");
    // Space types (it would open the app otherwise), Backspace edits the search.
    assert_eq!(press(&mut launcher, Key::Space), vec![]);
    assert_eq!(launcher.search_text(), "2 ");
    assert_eq!(press(&mut launcher, Key::Backspace), vec![]);
    assert_eq!(launcher.search_text(), "2");
    assert!(launcher_selected(&launcher, "App 20"));
    press(&mut launcher, Key::Right);
    assert!(launcher_selected(&launcher, "App 21"));
    let twenty_one = apps.listed()[20];
    assert_eq!(
        press(&mut launcher, Key::Enter),
        vec![Request::Launch(twenty_one)]
    );
    // In the search field Space is typed and opens nothing.
    press(&mut launcher, Key::Up);
    assert!(launcher_selected(&launcher, search));
    assert_eq!(press(&mut launcher, Key::Space), vec![]);
    assert_eq!(launcher.search_text(), "2 ");
    // Escape closes.
    assert_eq!(press(&mut launcher, Key::Escape), vec![Request::Close]);
    assert!(
        launcher.ui.issues().is_empty(),
        "{:?}",
        launcher.ui.issues()
    );
}

/// An app tile pressed and moved past 8 px asks the shell to drag it out (only while
/// the desktop shows its items); the release then opens nothing. A smaller wobble is
/// still a click.
#[test]
fn an_app_dragged_out_of_the_launcher() {
    use sash_shell::launcher::{Launcher, Request};
    use sash_ui::{Input, Pointer};
    let apps = many_apps();
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut launcher = Launcher::new(Theme::dark(), loader);
    launcher.reset(&apps, Vec::new());
    let size = (
        sash_shell::launcher::WIDTH as u32,
        sash_shell::launcher::HEIGHT as u32,
    );
    View::configure(&mut launcher.ui, size);
    let all = launcher_node(&launcher, "All apps");
    let now = std::time::Duration::ZERO;
    launcher.ui.set_focus(Some(all));
    launcher.input(Input::Key(sash_ui::Key::Enter), now, &apps);
    launcher.handle(&apps);
    View::configure(&mut launcher.ui, size);
    let tile = launcher
        .ui
        .tree()
        .get(launcher_node(&launcher, "App 03"))
        .map(|n| n.rect())
        .expect("the tile");
    let (x, y) = (
        f64::from(tile.x + tile.w / 2),
        f64::from(tile.y + tile.h / 2),
    );
    let index = apps.listed()[2];
    let gesture = |launcher: &mut Launcher, by: f64| {
        let mut out = Vec::new();
        for p in [
            Pointer::Motion { x, y },
            Pointer::Press { x, y },
            Pointer::Motion { x: x + by, y },
        ] {
            launcher.input(Input::Pointer(p), now, &apps);
            out.extend(launcher.handle(&apps));
        }
        let released = Pointer::Release { x: x + by, y };
        launcher.input(Input::Pointer(released), now, &apps);
        (out, launcher.handle(&apps))
    };
    // The desktop's items off: no drag, the release on the tile opens it.
    assert_eq!(
        gesture(&mut launcher, 13.0),
        (vec![], vec![Request::Launch(index)])
    );
    launcher.set_drag_out(true);
    assert_eq!(
        gesture(&mut launcher, 13.0),
        (vec![Request::Drag(index)], vec![])
    );
    assert_eq!(
        gesture(&mut launcher, 5.0),
        (vec![], vec![Request::Launch(index)])
    );
}

/// A short output keeps the search, the recent files and the footer whole with fewer
/// grid rows; the full height (712) has three, 607 two, and one row needs 502 (the
/// floor: a shorter launcher is cut, a known limit). The VM's 1280 x 800 leaves 669,
/// which holds two.
#[test]
fn the_launcher_fits_a_short_output() {
    use sash_shell::launcher::{HEIGHT, Launcher, WIDTH};
    let apps = apps();
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut launcher = Launcher::new(Theme::dark(), loader);
    launcher.set_account("Alex Doe");
    launcher.reset(&apps, Vec::new());
    for height in [HEIGHT, 669, 607, 502] {
        launcher.fit(height, &apps);
        View::configure(&mut launcher.ui, (WIDTH as u32, height as u32));
        let power = launcher
            .ui
            .semantics()
            .into_iter()
            .find(|s| matches!(s.name, Some(sash_ui::Text::Own(n)) if n == "Power"))
            .map(|s| s.rect)
            .expect("Power");
        assert_eq!((power.w, power.h), (34, 34), "{height}: Power whole");
        assert!(
            power.bottom() <= height - 21,
            "{height}: Power at {power:?}, above the padding"
        );
    }
}

/// A made-up app icon: a teal rounded square (goldens read no icon theme).
struct TestAppIcon;

impl sash_ui::IconSource for TestAppIcon {
    fn raster(&self, px: u32, _scale: f32) -> Option<Rc<sash_ui::IconRaster>> {
        let mut out = Vec::with_capacity((px * px * 4) as usize);
        let r = px as f32 * 0.22;
        for y in 0..px {
            for x in 0..px {
                let (fx, fy) = (x as f32 + 0.5, y as f32 + 0.5);
                let cx = fx.clamp(r, px as f32 - r);
                let cy = fy.clamp(r, px as f32 - r);
                let d = ((fx - cx).powi(2) + (fy - cy).powi(2)).sqrt();
                let a = (r + 0.5 - d).clamp(0.0, 1.0);
                let a8 = (a * 255.0) as u8;
                let pre = |v: f32| (v * a) as u8;
                out.extend_from_slice(&[pre(40.0), pre(150.0 + y as f32), pre(140.0), a8]);
            }
        }
        Some(Rc::new(sash_ui::IconRaster::Color(out)))
    }
}

/// A made-up wallpaper to look at glass over: a diagonal gradient with a light band.
fn backdrop(w: u32, h: u32) -> Vec<u8> {
    let mut px = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let t = (x + y) as f32 / (w + h) as f32;
            let band = if (x / 40 + y / 40) % 7 == 0 {
                60.0
            } else {
                0.0
            };
            px.extend_from_slice(&[
                (40.0 + 140.0 * t + band).min(255.0) as u8,
                (70.0 + 60.0 * (1.0 - t) + band).min(255.0) as u8,
                (110.0 + 90.0 * t).min(255.0) as u8,
                255,
            ]);
        }
    }
    px
}

/// `top` (premultiplied RGBA) over `bottom` (opaque).
fn over(top: &[u8], bottom: &mut [u8]) {
    for (t, b) in top
        .as_chunks::<4>()
        .0
        .iter()
        .zip(bottom.as_chunks_mut::<4>().0)
    {
        let keep = 255 - u32::from(t[3]);
        for c in 0..4 {
            b[c] = (u32::from(t[c]) + (u32::from(b[c]) * keep + 127) / 255).min(255) as u8;
        }
    }
}

/// A request as an app sends it (made-up content).
fn toast_request(
    app: &str,
    summary: &str,
    body: &str,
    actions: &[&str],
) -> sash_shell::notifications::Request {
    sash_shell::notifications::Request {
        app_name: app.into(),
        app_icon: String::new(),
        summary: summary.into(),
        body: body.into(),
        actions: actions.iter().map(|a| a.to_string()).collect(),
        hints: HashMap::new(),
        expire_timeout: -1,
    }
}

/// Every kind of toast of mockup 58 built so far (owner, 2026-12-20), dark and light,
/// at scales 1, 1.5 and 2, drawn over a made-up wallpaper.
#[test]
fn every_kind_of_toast() {
    use sash_shell::notifications::{Note, Urgency, banner::Banner};
    use zbus::zvariant::{OwnedValue, Value};
    let mut pixels = Vec::new();
    for y in 0..48u8 {
        for x in 0..48u8 {
            pixels.extend_from_slice(&[200 - x * 2, 120 + y, 90 + x, 255]);
        }
    }
    let image = OwnedValue::try_from(Value::from((
        48i32, 48i32, 192i32, true, 8i32, 4i32, pixels,
    )))
    .expect("image-data");
    let mut with_picture = toast_request(
        "Messages",
        "Alex Doe",
        "Look at this view from the harbour!",
        &["default", "Open", "reply", "Reply"],
    );
    with_picture.hints.insert("image-data".to_owned(), image);
    let mut drive = Note::new(
        6,
        toast_request(
            "Devices",
            "Backup disk",
            "A drive was connected",
            &["default", "Open", "eject", "Eject"],
        ),
        0,
    );
    drive.plate = Some(sash_ui::Symbol::Removable);
    let mut critical = Note::new(
        7,
        toast_request(
            "Devices",
            "Backup disk was removed",
            "Files that were being copied may be incomplete.",
            &[],
        ),
        0,
    );
    critical.plate = Some(sash_ui::Symbol::Removable);
    critical.urgency = Urgency::Critical;
    let long = "Lunch at noon by the harbour? I booked a table for four, so bring whoever \
                wants to come along and we can talk about the plan there. The forecast says \
                sun until three, then wind from the west, so a coat is a good idea. We can \
                walk to the old crane after and look at the boats coming in.";
    let mut reply = toast_request(
        "Chat",
        "Sam Lee",
        "Are you coming to the meeting?",
        &["default", "Open", "inline-reply", "Reply", "mute", "Mute"],
    );
    reply.hints.insert(
        "x-kde-reply-placeholder-text".to_owned(),
        OwnedValue::from(zbus::zvariant::Str::from("Reply to Sam")),
    );
    let reply = Note::new(11, reply, 0);
    let mut progress = toast_request(
        "Files",
        "Copying 3 files to Backup",
        "1.2 GB of 2.0 GB, about a minute left",
        &["cancel", "Cancel"],
    );
    progress
        .hints
        .insert("value".to_owned(), OwnedValue::from(62i32));
    let mut summary = Note::own(
        10,
        "Do not disturb",
        "7 notifications came in".into(),
        "From Mail, Chat and 2 others.",
        sash_ui::Symbol::Suspend,
    );
    summary.actions = vec![sash_shell::notifications::Action {
        key: "show".into(),
        label: "Show them".into(),
    }];
    let mut playing = Note::own(
        14,
        "Music",
        "Northern Lights".into(),
        "",
        sash_ui::Symbol::Play,
    );
    playing.media = true;
    fn now_playing(cover: bool, playing: bool) -> sash_shell::popover::QuickMedia {
        sash_shell::popover::QuickMedia {
            key: 1,
            title: "Northern Lights".into(),
            artist: "The Harbour Band".into(),
            player: "Music".into(),
            icon: None,
            art: cover.then(quadrant_art),
            playing,
            can_previous: true,
            can_next: true,
            can_play_pause: true,
        }
    }
    type Setup = fn(&mut Banner);
    let kinds: Vec<(&str, Note, bool, Setup)> = vec![
        (
            "plain",
            Note::new(
                1,
                toast_request("Calendar", "Stand-up in 5 minutes", "Room 2", &[]),
                0,
            ),
            true,
            |_| {},
        ),
        (
            "buttons",
            Note::new(
                2,
                toast_request(
                    "Mail",
                    "Alex Doe",
                    "Lunch at noon by the harbour?",
                    &["default", "Open", "reply", "Reply"],
                ),
                0,
            ),
            true,
            |_| {},
        ),
        (
            "more",
            Note::new(
                3,
                toast_request(
                    "Chat",
                    "Sam Lee",
                    "Are you coming to the meeting?",
                    &[
                        "default", "Open", "yes", "Yes", "no", "No", "later", "Later", "mute",
                        "Mute",
                    ],
                ),
                0,
            ),
            true,
            |b| b.set_menu_open(true),
        ),
        ("picture", Note::new(4, with_picture, 0), true, |_| {}),
        (
            "long",
            Note::new(
                5,
                toast_request("Mail", "Alex Doe, Sam Lee and Kim Park", long, &[]),
                0,
            ),
            true,
            |_| {},
        ),
        (
            "opened",
            Note::new(
                5,
                toast_request("Mail", "Alex Doe, Sam Lee and Kim Park", long, &[]),
                0,
            ),
            true,
            |b| b.set_opened(true),
        ),
        (
            "markup",
            Note::new(
                8,
                toast_request(
                    "Build",
                    "Build finished",
                    "<b>sash-shell</b> built in <i>3 min 12 s</i>, see the <u>log</u> &amp; \
                     <a href=\"https://example.invalid\">report</a>",
                    &[],
                ),
                0,
            ),
            true,
            |_| {},
        ),
        ("reply", reply.clone(), true, |_| {}),
        ("replying", reply, true, |b| b.set_replying(true)),
        ("progress", Note::new(12, progress, 0), true, |_| {}),
        (
            "pile",
            Note::new(
                13,
                toast_request("Mail", "Kim Park", "The minutes from today", &[]),
                0,
            ),
            true,
            |b| b.set_pile(3),
        ),
        ("summary", summary, false, |_| {}),
        ("playing", playing.clone(), false, |b| {
            b.set_media(Some(now_playing(true, true)))
        }),
        ("playing-plate", playing, false, |b| {
            b.set_media(Some(now_playing(false, false)))
        }),
        ("system", drive, false, |_| {}),
        ("critical", critical, false, |_| {}),
    ];
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    for (name, note, app_icon, setup) in kinds {
        for (theme, mode) in [(Theme::dark(), "dark"), (Theme::light(), "light")] {
            for (scale, tag) in [(1.0f32, "x1"), (1.5, "x1.5"), (2.0, "x2")] {
                let mut banner =
                    Banner::with_time(theme, true, loader.clone(), &note, Some("now".into()));
                banner.ui.set_scale(scale);
                if app_icon {
                    banner.set_app_icon(Some(Rc::new(TestAppIcon)), &note);
                }
                setup(&mut banner);
                let (w, h) = banner.size();
                let (dw, dh) = (
                    (w as f32 * scale).round() as u32,
                    (h as f32 * scale).round() as u32,
                );
                View::configure(&mut banner.ui, (dw, dh));
                let mut toast = vec![0u8; (dw * dh * 4) as usize];
                let mut canvas =
                    Canvas::new(&mut toast, dw, dh, Rect::new(0, 0, dw as i32, dh as i32))
                        .expect("canvas")
                        .with_scale(scale);
                banner.ui.draw(&mut canvas);
                assert!(
                    banner.ui.issues().is_empty(),
                    "{name}: every control is named"
                );
                assert!(
                    banner.ui.layout_issues().is_empty(),
                    "{name}: {:?}",
                    banner.ui.layout_issues()
                );
                let mut out = backdrop(dw, dh);
                over(&toast, &mut out);
                golden(&format!("toast-{name}-{mode}-{tag}"), &out, dw, dh);
            }
        }
    }
}

/// Made-up tray icons: a teal disc, a blue square, a white ring.
fn tray_pictures() -> [sash_shell::notifications::NoteIcon; 3] {
    use sash_shell::notifications::NoteIcon;
    let picture = |paint: &dyn Fn(f32, f32) -> [u8; 4]| {
        let side = 42u32;
        let mut rgba = Vec::with_capacity((side * side * 4) as usize);
        for y in 0..side {
            for x in 0..side {
                let (dx, dy) = (x as f32 - 20.5, y as f32 - 20.5);
                rgba.extend_from_slice(&paint(dx, dy));
            }
        }
        NoteIcon::Image {
            width: side,
            height: side,
            rgba: rgba.into(),
        }
    };
    [
        picture(&|dx, dy| {
            if dx * dx + dy * dy < 400.0 {
                [94, 196, 190, 255]
            } else {
                [0; 4]
            }
        }),
        picture(&|dx, dy| {
            if dx.abs() < 17.0 && dy.abs() < 17.0 {
                [10, 132, 255, 255]
            } else {
                [0; 4]
            }
        }),
        picture(&|dx, dy| {
            let d = (dx * dx + dy * dy).sqrt();
            if (14.0..20.0).contains(&d) {
                [235, 235, 235, 255]
            } else {
                [0; 4]
            }
        }),
    ]
}

/// The tray capsule (mockup 60; CLAUDE.md, "The tray"): three icons with the arrow, dark
/// and light; the arrow while the popup is open; the gap a dragged icon opens.
#[test]
fn the_dock_with_the_tray() {
    use sash_shell::{dock::TrayTile, notifications::banner::note_icon};
    use sash_ui::Text;
    let pictures = tray_pictures();
    for (theme, name, open, gap) in [
        (Theme::dark(), "dock-tray-dark-x1", false, None),
        (Theme::light(), "dock-tray-light-x1", false, None),
        (Theme::dark(), "dock-tray-open-dark-x1", true, None),
        (Theme::light(), "dock-tray-open-light-x1", true, None),
        (Theme::dark(), "dock-tray-gap-dark-x1", true, Some(1)),
    ] {
        let apps = apps();
        let loader = Rc::new(RefCell::new(fixture_icons()));
        let mut dock = Dock::new(theme, loader.clone(), dock::Side::Bottom);
        let tiles = pictures
            .iter()
            .enumerate()
            .map(|(i, p)| TrayTile {
                key: i as u64 + 1,
                icon: note_icon(&loader, p).expect("a picture"),
                name: Text::from("Example"),
            })
            .collect();
        dock.set_tray(tiles, true, gap);
        dock.set_tray_open(open);
        let mut windows = HashMap::new();
        windows.insert(1, win("t", "foot", dock::FOCUSED));
        let clock = Local {
            hour: 14,
            minute: 32,
            second: 0,
            weekday: 6,
            day: 7,
            month: 10,
            year: 2026,
        };
        dock.update(&apps, &windows, false, Some(clock));
        let w = dock.width();
        let h = dock::HEIGHT as u32;
        View::configure(&mut dock.ui, (w, h));
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
        dock.ui.draw(&mut canvas);
        // The capsule: 116 wide; the arrow's square 4 in, 4 before the first icon.
        let (items, arrow) = dock.tray_rects();
        let arrow = arrow.expect("the arrow");
        assert_eq!((arrow.w, arrow.h), (21, 21));
        if gap.is_none() {
            assert_eq!(arrow.x - 4, items[2].1.x + 21 + 8 - 116);
            assert_eq!(items[0].1.x - arrow.right(), 4);
        } else {
            assert_eq!(items[1].1.x - items[0].1.right(), 8 + 21 + 8, "the gap");
        }
        golden(name, &pixels, w, h);
    }
}

/// The popup of hidden icons (mockup 60): six and eleven icons, one pointed at, a marked
/// place; the label over an icon with and without a status line. Over a made-up
/// backdrop, as the glass is translucent.
#[test]
fn the_tray_popup_and_its_label() {
    use sash_shell::{
        notifications::banner::note_icon,
        tray::popup::{Cell, Popup, label},
    };
    use sash_text::ClientText;
    use sash_ui::{Input, Pointer, Text};
    let loader = Rc::new(RefCell::new(fixture_icons()));
    let pictures = tray_pictures();
    let shot = |ui: &mut sash_ui::Ui, (w, h): (u32, u32), scale: f32, name: &str| {
        View::configure(ui, (w, h));
        ui.set_scale(scale);
        let px = |v: u32| (v as f32 * scale).round() as u32;
        let (dw, dh) = (px(w), px(h));
        let mut pixels = vec![0u8; (dw * dh * 4) as usize];
        let mut canvas = Canvas::new(&mut pixels, dw, dh, Rect::sized(dw as i32, dh as i32))
            .expect("canvas")
            .with_scale(scale);
        ui.draw(&mut canvas);
        assert!(ui.issues().is_empty(), "{name}: every control is named");
        assert!(ui.layout_issues().is_empty(), "{name}");
        let mut out = backdrop(dw, dh);
        over(&pixels, &mut out);
        golden(name, &out, dw, dh);
    };
    for (theme, mode) in [(Theme::dark(), "dark"), (Theme::light(), "light")] {
        for (n, marked, scale, name) in [
            (6, None, 1.0, "6"),
            (6, None, 2.0, "6-x2"),
            (11, None, 1.0, "11"),
            (4, Some(1), 1.0, "marked"),
        ] {
            let mut popup = Popup::new(theme, true);
            let cells = (0..n)
                .map(|i| Cell {
                    key: i,
                    icon: note_icon(&loader, &pictures[i as usize % 3]).expect("a picture"),
                    name: Text::from("Example"),
                })
                .collect();
            popup.set(cells, marked);
            let size = popup.size();
            View::configure(&mut popup.ui, size);
            if marked.is_none() {
                let r = popup.rect(1).expect("the second");
                let (x, y) = (f64::from(r.x + 17), f64::from(r.y + 17));
                popup.input(
                    Input::Pointer(Pointer::Motion { x, y }),
                    std::time::Duration::ZERO,
                );
                View::frame(&mut popup.ui, std::time::Duration::from_secs(1));
            }
            shot(
                &mut popup.ui,
                size,
                scale,
                &format!("tray-popup-{name}-{mode}"),
            );
        }
        for (status, name) in [("All files are synced", "status"), ("", "name")] {
            let title = Text::Client(ClientText::from("Example Drive"));
            let (mut ui, size) = label(theme, title, &ClientText::from(status));
            shot(&mut ui, size, 1.0, &format!("tray-label-{name}-{mode}"));
        }
    }
}

/// On a left or right dock the capsule is a column: the chevron first, then the items
/// 8 apart along the dock, centred across it (CLAUDE.md, "The tray").
#[test]
fn the_tray_on_a_side_dock_is_a_column() {
    use sash_shell::dock::TrayTile;
    use sash_ui::{
        Text,
        icon::{Symbol, SymbolIcon},
    };
    for side in [dock::Side::Left, dock::Side::Right] {
        let loader = Rc::new(RefCell::new(IconLoader::system()));
        let mut dock = Dock::new(Theme::dark(), loader.clone(), side);
        let tiles = (1..=3)
            .map(|key| TrayTile {
                key,
                icon: SymbolIcon::new(loader.clone(), Symbol::App),
                name: Text::from("Example"),
            })
            .collect();
        dock.set_tray(tiles, true, None);
        dock.update(&apps(), &HashMap::new(), false, None);
        let size = dock.size();
        View::configure(&mut dock.ui, size);
        let (items, chevron) = dock.tray_rects();
        let chevron = chevron.expect("the chevron");
        assert_eq!(items.len(), 3);
        assert!(
            chevron.y + chevron.h <= items[0].1.y,
            "{side:?}: the chevron first"
        );
        for pair in items.windows(2) {
            assert_eq!(pair[1].1.y - (pair[0].1.y + 21), 8, "{side:?}: 8 apart");
            assert_eq!(pair[1].1.x, pair[0].1.x, "{side:?}: one column");
        }
        assert_eq!(
            chevron.x + chevron.w / 2,
            items[0].1.x + items[0].1.w / 2,
            "{side:?}: centred across"
        );
    }
}

/// A tray item's menu (T2): made-up entries, a separator, a chosen check entry, a
/// disabled one, a submenu; and that submenu, with Back first.
#[test]
fn a_tray_menu() {
    use sash_shell::{
        menu::Menu,
        tray::menu::{Entry, Toggle},
    };
    use sash_text::ClientText;
    let e = |id: i32, label: &str| Entry {
        id,
        label: ClientText::from(label),
        enabled: true,
        separator: label.is_empty(),
        toggle: Toggle::None,
        submenu: false,
        children: Vec::new(),
    };
    let entries = [
        e(1, "Show window"),
        e(2, ""),
        Entry {
            toggle: Toggle::Check(true),
            ..e(3, "Mute sounds")
        },
        Entry {
            enabled: false,
            ..e(4, "Offline")
        },
        Entry {
            submenu: true,
            children: vec![e(6, "Online"), e(7, "Away")],
            ..e(5, "Status")
        },
        e(8, ""),
        e(9, "Quit"),
    ];
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    for (name, level, nested) in [
        ("tray-menu-dark-x1", &entries[..], false),
        ("tray-submenu-dark-x1", &entries[4].children[..], true),
    ] {
        let mut menu = Menu::for_tray_menu(Theme::dark(), &loader, 1, level, nested, true);
        let (w, h) = menu.size();
        View::configure(&mut menu.ui, (w, h));
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
        menu.ui.draw(&mut canvas);
        golden(name, &pixels, w, h);
    }
}

/// The polkit agent's prompt (step P1, docs/polkit-investigation.md): the dimmed
/// overlay with its card, made-up text; two people may answer; a wrong password's
/// message. Dark and light at scale 1, dark at 1.5 and 2. The field shows dots only;
/// Enter sends the text and empties the field; Escape cancels.
#[test]
fn the_authentication_prompt() {
    use sash_shell::authenticate::{Pressed, Prompt, Shown};
    use sash_text::ClientText;
    let shown = Shown {
        message: ClientText::from("Authentication is required to mount Made-up Disk 2000"),
        requester: Some(ClientText::from("made-up-files")),
        identities: vec![
            (1000, ClientText::from("alex")),
            (0, ClientText::from("root")),
        ],
        chosen: 1000,
        prompt: Some(ClientText::from("Password: ")),
        echo: false,
        note: Some((
            ClientText::from("Sorry, that didn't work. Please try again."),
            true,
        )),
        busy: false,
    };
    let mut prompt = Prompt::new(Theme::dark(), shown.clone());
    let (w, h) = (900u32, 600u32);
    let draw = |prompt: &mut Prompt, scale: f32| {
        let (pw, ph) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
        prompt.ui.set_scale(scale);
        View::configure(&mut prompt.ui, (pw, ph));
        let mut pixels = vec![0u8; (pw * ph * 4) as usize];
        let mut canvas = Canvas::new(&mut pixels, pw, ph, Rect::new(0, 0, pw as i32, ph as i32))
            .expect("canvas")
            .with_scale(scale);
        prompt.ui.draw(&mut canvas);
        (pixels, pw, ph)
    };
    // Typed: dots only.
    prompt
        .ui
        .type_text("made-up-secret", std::time::Duration::ZERO);
    let (pixels, pw, ph) = draw(&mut prompt, 1.0);
    assert!(prompt.ui.issues().is_empty(), "{:?}", prompt.ui.issues());
    golden("authentication-dark-x1", &pixels, pw, ph);
    for (scale, name) in [
        (1.5, "authentication-dark-x1_5"),
        (2.0, "authentication-dark-x2"),
    ] {
        let (pixels, pw, ph) = draw(&mut prompt, scale);
        golden(name, &pixels, pw, ph);
    }
    prompt.ui.set_theme(Theme::light());
    let (pixels, pw, ph) = draw(&mut prompt, 1.0);
    golden("authentication-light-x1", &pixels, pw, ph);

    // Enter sends the typed text once and empties the field.
    prompt
        .ui
        .key(sash_ui::Key::Enter, std::time::Duration::ZERO);
    assert_eq!(
        prompt.handle(),
        [Pressed::Authenticate("made-up-secret".into())]
    );
    let field = prompt.ui.focused().expect("the field keeps the keyboard");
    assert_eq!(prompt.ui.field_text(field), Some(""));
    // Debug never shows the password.
    assert!(!format!("{:?}", Pressed::Authenticate("made-up-secret".into())).contains("secret"));
    // Busy: nothing more is sent; Escape still cancels.
    prompt.update(Shown {
        busy: true,
        ..shown.clone()
    });
    prompt.ui.type_text("x", std::time::Duration::ZERO);
    prompt
        .ui
        .key(sash_ui::Key::Enter, std::time::Duration::ZERO);
    assert_eq!(prompt.handle(), []);
    prompt
        .ui
        .key(sash_ui::Key::Escape, std::time::Duration::ZERO);
    assert_eq!(prompt.handle(), [Pressed::Cancel]);
}

/// The volume and brightness indicator (the owner's mockup 23): its states stacked in
/// one sheet per appearance, as the mockup lists them (dark: 62, 18, 0, 100, muted at
/// 62, brightness 80; light: 62 and muted), and 62 dark at scales 1.5 and 2. The card
/// is drawn over nothing (its glass is see-through).
#[test]
fn the_volume_indicator() {
    use sash_shell::osd::{Kind, Osd};
    use std::time::Duration;
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let (w, h) = Osd::size();
    let sheet = |theme: Theme, states: &[(Kind, u8, bool)], scale: f32| {
        let (pw, ph) = (
            (w as f32 * scale).round() as u32,
            (h as f32 * scale).round() as u32,
        );
        let mut sheet = Vec::new();
        for &(kind, percent, muted) in states {
            let mut osd = Osd::new(theme, true, loader.clone(), kind);
            osd.show(kind, percent, muted, true, Duration::ZERO, false);
            assert!(osd.ui.issues().is_empty(), "every control is named");
            osd.ui.set_scale(scale);
            View::configure(&mut osd.ui, (pw, ph));
            let mut pixels = vec![0u8; (pw * ph * 4) as usize];
            let mut canvas =
                Canvas::new(&mut pixels, pw, ph, Rect::new(0, 0, pw as i32, ph as i32))
                    .expect("canvas")
                    .with_scale(scale);
            osd.ui.draw(&mut canvas);
            sheet.extend(pixels);
        }
        (sheet, pw, ph * states.len() as u32)
    };
    let (dark, sw, sh) = sheet(
        Theme::dark(),
        &[
            (Kind::Volume, 62, false),
            (Kind::Volume, 18, false),
            (Kind::Volume, 0, false),
            (Kind::Volume, 100, false),
            (Kind::Volume, 62, true),
            (Kind::Brightness, 80, false),
        ],
        1.0,
    );
    golden("osd-dark-x1", &dark, sw, sh);
    let (light, sw, sh) = sheet(
        Theme::light(),
        &[(Kind::Volume, 62, false), (Kind::Volume, 62, true)],
        1.0,
    );
    golden("osd-light-x1", &light, sw, sh);
    for (scale, name) in [(1.5, "osd-dark-x1_5"), (2.0, "osd-dark-x2")] {
        let (pixels, sw, sh) = sheet(Theme::dark(), &[(Kind::Volume, 62, false)], scale);
        golden(name, &pixels, sw, sh);
    }
}

/// Sash's own apps in the dock with their own icons (owner, 2026-12-15): Files,
/// Software, the Text Editor and Settings, full colour, no stand-in plate.
#[test]
fn the_dock_with_sash_apps() {
    let mut apps = Apps::from_entries(Vec::new());
    apps.add_files();
    apps.add_software();
    apps.add_text_editor();
    apps.add_settings();
    apps.set_pinned_ids(&[
        "sash-files.desktop".into(),
        "sash-software.desktop".into(),
        "sash-text-editor.desktop".into(),
        "sash-settings.desktop".into(),
    ]);
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut dock = Dock::new(Theme::dark(), loader, dock::Side::Bottom);
    let mut windows = HashMap::new();
    windows.insert(1, win("s", "sash-settings", dock::FOCUSED));
    dock.update(&apps, &windows, false, None);
    let w = dock.width();
    let h = dock::HEIGHT as u32;
    View::configure(&mut dock.ui, (w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    dock.ui.draw(&mut canvas);
    golden("dock-sash-apps-dark-x1", &pixels, w, h);
}

/// The window switcher's panel (the owner's mockup 31): three windows (a tall one, a
/// wide one, a screen-shaped one) with the second selected, dark and light at scale 1
/// and dark at 1.5 and 2. Drawn over nothing; sash-wm draws the previews into the
/// rectangles inside the rings.
#[test]
fn the_window_switcher() {
    use sash_shell::switcher::{Entry, Panel};
    use sash_ui::icon::{Symbol, SymbolIcon};
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let entries = || {
        [
            ("Terminal", (1135, 1165)),
            (
                "A very long window title that has to be cut short",
                (1885, 965),
            ),
            ("Files", (5120, 1440)),
        ]
        .into_iter()
        .map(|(title, size)| Entry {
            title: title.into(),
            icon: SymbolIcon::new(loader.clone(), Symbol::App),
            size,
        })
        .collect::<Vec<_>>()
    };
    let draw = |theme: Theme, scale: f32| {
        let mut panel = Panel::new(theme, true, entries(), 1, 5120);
        assert!(panel.ui.issues().is_empty(), "every control is named");
        let (w, h) = panel.size();
        let (pw, ph) = (
            (w as f32 * scale).round() as u32,
            (h as f32 * scale).round() as u32,
        );
        panel.ui.set_scale(scale);
        View::configure(&mut panel.ui, (pw, ph));
        let mut pixels = vec![0u8; (pw * ph * 4) as usize];
        let mut canvas = Canvas::new(&mut pixels, pw, ph, Rect::new(0, 0, pw as i32, ph as i32))
            .expect("canvas")
            .with_scale(scale);
        panel.ui.draw(&mut canvas);
        (pixels, pw, ph)
    };
    let (dark, w, h) = draw(Theme::dark(), 1.0);
    assert_eq!(h, 322, "the mockup's height");
    golden("switcher-dark-x1", &dark, w, h);
    let (light, w, h) = draw(Theme::light(), 1.0);
    golden("switcher-light-x1", &light, w, h);
    for (scale, name) in [(1.5, "switcher-dark-x1_5"), (2.0, "switcher-dark-x2")] {
        let (pixels, w, h) = draw(Theme::dark(), scale);
        golden(name, &pixels, w, h);
    }
}

/// The desktop's items on the stand-in wallpaper (made-up names in a temporary
/// folder): a selection, the selection box, and a drag with the flashlight.
/// A made-up icon theme ("hicolor", the lookup's last resort) and MIME database for
/// the desktop's goldens, so they never depend on the host's icons or types.
fn desktop_fixtures(root: &std::path::Path) -> (IconLoader, sash_files::mime::Mime) {
    let theme = root.join("icons/hicolor");
    let dirs = ["scalable/places", "scalable/mimetypes"];
    for dir in dirs {
        std::fs::create_dir_all(theme.join(dir)).unwrap();
    }
    let mut index = format!(
        "[Icon Theme]\nName=hicolor\nDirectories={}\n",
        dirs.join(",")
    );
    for dir in dirs {
        index.push_str(&format!(
            "\n[{dir}]\nSize=64\nMinSize=1\nMaxSize=512\nType=Scalable\n"
        ));
    }
    std::fs::write(theme.join("index.theme"), index).unwrap();
    // Plain shapes in grey tones (test pictures, not design values).
    let picture = |shade: &str, path: &str| {
        format!(
            "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"64\" height=\"64\" \
             viewBox=\"0 0 64 64\"><path fill=\"{shade}\" d=\"{path}\"/></svg>"
        )
    };
    std::fs::write(
        theme.join("scalable/places/folder.svg"),
        picture("#7a8a9a", "M6 12h18l6 6h28v34H6z"),
    )
    .unwrap();
    for (name, shade) in [
        ("text-x-generic", "#c8ccd0"),
        ("x-office-spreadsheet", "#90a090"),
        ("application-x-generic", "#a0a4a8"),
    ] {
        std::fs::write(
            theme.join(format!("scalable/mimetypes/{name}.svg")),
            picture(shade, "M16 6h22l10 10v42H16z"),
        )
        .unwrap();
    }
    let loader = IconLoader::new(vec![root.join("icons")], Vec::new(), "hicolor", false);
    let mime = root.join("mime");
    std::fs::create_dir_all(mime.join("text")).unwrap();
    std::fs::write(
        mime.join("globs2"),
        "50:text/plain:*.txt\n50:application/vnd.oasis.opendocument.spreadsheet:*.ods\n\
         50:application/x-desktop:*.desktop\n",
    )
    .unwrap();
    std::fs::write(
        mime.join("generic-icons"),
        "application/vnd.oasis.opendocument.spreadsheet:x-office-spreadsheet\n",
    )
    .unwrap();
    std::fs::write(
        mime.join("text/plain.xml"),
        "<mime-type><comment>Plain text document</comment></mime-type>",
    )
    .unwrap();
    (loader, sash_files::mime::Mime::load(&mime))
}

fn desktop_scene(theme: Theme, scale: f32, drag: bool) -> (Vec<u8>, u32, u32) {
    use sash_shell::desktop_items::{Desktop, grid::Cell};
    use sash_ui::{Input, Pointer};
    let dir = std::env::temp_dir().join(format!(
        "sash-shell-look-desktop-{}-{}-{drag}",
        std::process::id(),
        (scale * 10.0) as u32
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("Projects")).unwrap();
    for name in [
        "Notes.txt",
        "Budget.ods",
        "A rather long name that needs two lines and more.txt",
    ] {
        std::fs::write(dir.join(name), b"x").unwrap();
    }
    std::fs::write(
        dir.join("Terminal.desktop"),
        sash_shell::desktop_items::shortcut::text("foot.desktop"),
    )
    .unwrap();
    let apps = apps();
    let fixtures = dir.with_extension("fixtures");
    let _ = std::fs::remove_dir_all(&fixtures);
    let (loader, mime) = desktop_fixtures(&fixtures);
    let loader = Rc::new(RefCell::new(loader));
    let mut d = Desktop::new(theme, loader, dir.clone(), None, None).with_mime(mime);
    d.animated = false;
    d.set_scale(scale);
    let size = (640, 420);
    d.set_area(size, dock::Side::Bottom, dock::ZONE, &apps);
    let center = |d: &Desktop, c: u16, r: u16| {
        let rect = d.grid.rect(Cell::new(c, r));
        (
            f64::from(rect.x + rect.w / 2),
            f64::from(rect.y + rect.h / 2),
        )
    };
    let now = std::time::Duration::ZERO;
    if drag {
        let i = d.index_of("Notes.txt").unwrap();
        d.click(i, &apps);
        let from = center(&d, d.items[i].cell.col, d.items[i].cell.row);
        d.drag_started(i, from);
        let to = center(&d, 3, 1);
        d.drag_over(to.0 + 20.0, to.1 - 10.0, &apps);
    } else {
        let i = d.index_of("Projects").unwrap();
        d.click(i, &apps);
        let (x0, y0) = center(&d, 4, 1);
        let (x1, y1) = center(&d, 2, 0);
        d.input(Input::Pointer(Pointer::Press { x: x0, y: y0 }), now, &apps);
        d.input(Input::Pointer(Pointer::Motion { x: x1, y: y1 }), now, &apps);
    }
    let (w, h) = (
        (size.0 as f32 * scale) as u32,
        (size.1 as f32 * scale) as u32,
    );
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas = Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32))
        .expect("canvas")
        .with_scale(scale);
    let (from, to) = sash_shell::wallpaper::stand_in(theme.tokens);
    sash_shell::wallpaper::draw_gradient(&mut canvas, (w, h), from, to);
    d.draw(&mut canvas);
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(&fixtures);
    (pixels, w, h)
}

#[test]
fn the_desktop() {
    let (pixels, w, h) = desktop_scene(Theme::dark(), 1.0, false);
    golden("desktop-dark-x1", &pixels, w, h);
    let (pixels, w, h) = desktop_scene(Theme::light(), 1.0, false);
    golden("desktop-light-x1", &pixels, w, h);
    let (pixels, w, h) = desktop_scene(Theme::dark(), 2.0, true);
    golden("desktop-drag-dark-x2", &pixels, w, h);
}

/// The login screen (sash-greeter; docs/design.md, "LOGIN SCREEN") as drawn: the
/// password view over the built-in wallpaper at scales 1 and 2, and the users' choices
/// open, against a fake sash-dm that asks for a password (the other end of a socket
/// pair; never a real one). Made-up people and sessions.
mod login_screen {
    use std::{os::unix::net::UnixStream, time::Duration};

    use sash_dm::{Got, Kind, MAX_FRAME, Reply, Request, receive, send};
    use sash_shell::greeter::{
        Greeter, Phase,
        data::{Account, Session},
    };
    use sash_text::ClientText;
    use sash_ui::{
        Canvas, Input, Key, Rect,
        app::{App, Ctl, Event},
    };

    fn fake_dm() -> UnixStream {
        let (theirs, mut socket) = sash_dm::pair().unwrap();
        std::thread::spawn(move || {
            let mut number = 0;
            while let Ok(Got::Frame(f)) = receive(&mut socket, MAX_FRAME) {
                let reply = match Request::decode(f.bytes()) {
                    Ok(Request::Hello(n)) => {
                        number = n;
                        Reply::Success
                    }
                    _ => Reply::Prompt(Kind::Secret, "Password: ".into()),
                };
                if send(&mut socket, &reply.encode(number)).is_err() {
                    return;
                }
            }
        });
        theirs
    }

    fn greeter(scale: f32, logical: (u32, u32)) -> (Greeter, Ctl, (u32, u32)) {
        let accounts = vec![
            Account {
                name: "alice".into(),
                real: "Alice Example".into(),
                uid: 1000,
            },
            Account {
                name: "bob".into(),
                real: "Bob Builder".into(),
                uid: 1001,
            },
        ];
        let sessions = vec![
            Session {
                id: "hyprland.desktop".into(),
                name: ClientText::from("Hyprland"),
                cmd: vec!["Hyprland".into()],
            },
            Session {
                id: "sash.desktop".into(),
                name: ClientText::from("Sash"),
                cmd: vec!["/usr/bin/sash-wm".into()],
            },
        ];
        let mut g = Greeter::new(accounts, sessions, None, Some(fake_dm()))
            .with_animations(false)
            .with_fixed_clock("14:32", "Wednesday 16 December");
        let mut ctl = Ctl::detached();
        g.start(&mut ctl);
        let size = (
            (logical.0 as f32 * scale) as u32,
            (logical.1 as f32 * scale) as u32,
        );
        g.screen.as_mut().unwrap().ui.set_scale(scale);
        let surface = g.surface().unwrap();
        g.event(Event::Configured { surface, size }, &mut ctl);
        // The talk with sash-dm starts once the first picture was shown.
        let (w, h) = size;
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let all = Rect::new(0, 0, w as i32, h as i32);
        g.draw(
            surface,
            &mut Canvas::new(&mut pixels, w, h, all).expect("canvas"),
        );
        g.frame(surface, ctl.now(), &mut ctl);
        wake(&mut g, &mut ctl);
        let end = std::time::Instant::now() + Duration::from_secs(10);
        while g.phase() != Phase::Asking {
            assert!(std::time::Instant::now() < end, "sash-dm's prompt");
            std::thread::sleep(Duration::from_millis(2));
            g.dm_arrived(&mut ctl);
        }
        (g, ctl, size)
    }

    /// A key wakes it (and is not typed).
    fn wake(g: &mut Greeter, ctl: &mut Ctl) {
        let (surface, now) = (g.surface().unwrap(), ctl.now());
        let input = Input::Text("w".into());
        g.event(
            Event::Input {
                surface,
                input,
                now,
            },
            ctl,
        );
    }

    fn draw(g: &mut Greeter, (w, h): (u32, u32)) -> Vec<u8> {
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas = Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32))
            .expect("canvas")
            .with_scale(g.screen.as_ref().unwrap().ui.scale());
        g.draw_screen(&mut canvas);
        pixels
    }

    #[test]
    fn the_login_screen() {
        for (scale, name) in [(1.0, "login-dark-x1"), (2.0, "login-dark-x2")] {
            let (mut g, _ctl, size) = greeter(scale, (1024, 640));
            let pixels = draw(&mut g, size);
            super::golden(name, &pixels, size.0, size.1);
        }
    }

    /// The login screen shows the chosen user's shared lock screen picture
    /// (login_background), else the built-in gradient.
    #[test]
    fn the_login_screen_shows_the_users_lock_picture() {
        use std::os::unix::fs::PermissionsExt;
        let uid = sash_shell::login_background::own_uid().unwrap();
        let dir = std::env::temp_dir().join(format!("sash-login-bg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mine = dir.join(uid.to_string());
        std::fs::create_dir_all(&mine).unwrap();
        std::fs::set_permissions(&mine, std::fs::Permissions::from_mode(0o755)).unwrap();
        // A plain red picture.
        let (w, h) = (16u32, 16u32);
        let mut bytes = Vec::new();
        {
            let mut enc = png::Encoder::new(&mut bytes, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut writer = enc.write_header().unwrap();
            writer
                .write_image_data(&[255, 0, 0, 255].repeat((w * h) as usize))
                .unwrap();
        }
        let file = mine.join("background.png");
        std::fs::write(&file, bytes).unwrap();
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o644)).unwrap();

        let make = |shared: Option<std::path::PathBuf>| {
            let accounts = vec![Account {
                name: "alice".into(),
                real: "Alice Example".into(),
                uid,
            }];
            let mut g = Greeter::new(accounts, Vec::new(), None, None)
                .with_animations(false)
                .with_fixed_clock("14:32", "Wednesday 16 December")
                .with_backgrounds(shared);
            let mut ctl = Ctl::detached();
            g.start(&mut ctl);
            let surface = g.surface().unwrap();
            g.event(
                Event::Configured {
                    surface,
                    size: (320, 200),
                },
                &mut ctl,
            );
            draw(&mut g, (320, 200))
        };
        let with = make(Some(dir.clone()));
        let without = make(None);
        // The top-left corner is wallpaper in both.
        let at = |p: &[u8]| p[..4].to_vec();
        assert_ne!(
            at(&with),
            at(&without),
            "the shared picture, not the gradient"
        );
        assert_eq!(
            without,
            make(Some(dir.join("missing"))),
            "no picture: the gradient"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// The lock screen's blurred picture, shared by the shell (login_background::
    /// share_pixels), is what the login screen draws: the same pixels as the lock screen
    /// where only the picture shows (mockup 46: the greeter matches the lock screen).
    #[test]
    fn the_login_screen_shows_the_blurred_picture() {
        use sash_shell::lockscreen::{blur_picture, colour_picture};
        let uid = sash_shell::login_background::own_uid().unwrap();
        let dir = std::env::temp_dir().join(format!("sash-login-blur-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let size = (320u32, 200u32);
        // Sharp stripes 8 px wide, black and white.
        let sharp: Vec<u8> = (0..size.0 * size.1)
            .flat_map(|i| {
                let v = if ((i % size.0) / 8).is_multiple_of(2) {
                    0
                } else {
                    255
                };
                [v, v, v, 255]
            })
            .collect();
        let blurred = blur_picture(&sharp, size, 34.0);
        // Blurred: the stripes are gone away from the edges (which extend their last
        // stripe), every pixel near the middle grey; opaque everywhere.
        assert!(blurred.chunks(4).all(|p| p[3] == 255), "opaque");
        for (i, p) in blurred.chunks(4).enumerate() {
            let x = i as u32 % size.0;
            if (80..240).contains(&x) {
                assert!((i32::from(p[0]) - 128).abs() < 24, "blurred at {x}: {p:?}");
            }
        }
        assert_eq!(blur_picture(&sharp, size, 0.0), sharp, "no blur: as it is");
        sash_shell::login_background::share_pixels(&dir, uid, &blurred, size).unwrap();
        let shared = sash_shell::login_background::find(&dir, uid).expect("shared");
        assert_eq!(shared.draw(size).unwrap(), blurred, "kept exactly");
        let accounts = vec![Account {
            name: "alice".into(),
            real: "Alice Example".into(),
            uid,
        }];
        let mut g = Greeter::new(accounts, Vec::new(), None, None)
            .with_animations(false)
            .with_fixed_clock("14:32", "Wednesday 16 December")
            .with_backgrounds(Some(dir.clone()));
        let mut ctl = Ctl::detached();
        g.start(&mut ctl);
        let surface = g.surface().unwrap();
        g.event(Event::Configured { surface, size }, &mut ctl);
        let login = draw(&mut g, size);
        // The top rows are picture only on both screens.
        let row = (size.0 * 4) as usize;
        assert_eq!(
            &login[..row * 8],
            &blurred[..row * 8],
            "the blurred picture"
        );
        // A plain colour is shared the same way (it has no file).
        let teal = colour_picture(sash_theme::LOCK_COLOUR_TEAL, size);
        sash_shell::login_background::share_pixels(&dir, uid, &teal, size).unwrap();
        let shared = sash_shell::login_background::find(&dir, uid).expect("shared");
        assert_eq!(shared.draw(size).unwrap(), teal);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_login_screen_with_the_users_open() {
        let (mut g, mut ctl, size) = greeter(1.0, (1024, 640));
        let surface = g.surface().unwrap();
        let screen = g.screen.as_mut().unwrap();
        let user = screen
            .ui
            .semantics()
            .iter()
            .find(|x| x.focusable && matches!(&x.name, Some(sash_ui::Text::Own(n)) if n == "User"))
            .map(|x| x.id)
            .unwrap();
        screen.ui.set_focus(Some(user));
        g.event(
            Event::Input {
                surface,
                input: Input::Key(Key::Enter),
                now: ctl.now(),
            },
            &mut ctl,
        );
        // The focus ring glides to the chosen user: drawn where it ends.
        let later = ctl.now() + Duration::from_secs(1);
        g.screen.as_mut().unwrap().frame_damage(later);
        let pixels = draw(&mut g, size);
        super::golden("login-users-dark-x1", &pixels, size.0, size.1);
    }
}

/// The keyring's dialog (owner, 2026-12-22; docs/design.md, "Keyring dialog"): opening a
/// keyring after a wrong password, and a new password with the extra choice. Dark and
/// light at scale 1, dark at 1.5 and 2; no accessibility issue.
#[test]
fn the_keyring_dialog() {
    use sash_shell::keyring::{Ask, Kind, Shown, dialog::Dialog};
    use sash_text::ClientText;
    let unlock = Shown {
        ask: Ask {
            id: 1,
            kind: Kind::Password,
            title: ClientText::from("Unlock Keyring"),
            message: ClientText::from("Authentication required"),
            description: ClientText::from(
                "An application wants access to the keyring “Login”, but it is locked",
            ),
            warning: ClientText::from("The unlock password was incorrect"),
            choice: None,
            go: Some(ClientText::from("Unlock")),
            cancel: Some(ClientText::from("Cancel")),
        },
        busy: false,
    };
    let mut new = unlock.clone();
    new.ask.kind = Kind::NewPassword;
    new.ask.title = ClientText::from("New Keyring Password");
    new.ask.message = ClientText::from("Choose password for new keyring");
    new.ask.description = ClientText::from(
        "An application wants to create a new keyring called “Made-up”. Choose the password \
         you want to use for it.",
    );
    new.ask.warning = ClientText::default();
    new.ask.choice = Some((
        ClientText::from("Automatically unlock this keyring whenever I’m logged in"),
        true,
    ));
    new.ask.go = Some(ClientText::from("Create"));
    let (w, h) = (900u32, 600u32);
    let draw = |d: &mut Dialog, scale: f32| {
        let (pw, ph) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
        d.ui.set_scale(scale);
        View::configure(&mut d.ui, (pw, ph));
        let mut pixels = vec![0u8; (pw * ph * 4) as usize];
        let mut canvas = Canvas::new(&mut pixels, pw, ph, Rect::new(0, 0, pw as i32, ph as i32))
            .expect("canvas")
            .with_scale(scale);
        d.ui.draw(&mut canvas);
        assert!(d.ui.issues().is_empty(), "{:?}", d.ui.issues());
        (pixels, pw, ph)
    };
    for (shown, name) in [(&unlock, "keyring-unlock"), (&new, "keyring-new")] {
        let mut d = Dialog::new(Theme::dark(), shown);
        d.ui.type_text("made-up-secret", std::time::Duration::ZERO);
        for (scale, size) in [(1.0, "x1"), (1.5, "x1_5"), (2.0, "x2")] {
            let (pixels, pw, ph) = draw(&mut d, scale);
            golden(&format!("{name}-dark-{size}"), &pixels, pw, ph);
        }
        let mut d = Dialog::new(Theme::light(), shown);
        let (pixels, pw, ph) = draw(&mut d, 1.0);
        golden(&format!("{name}-light-x1"), &pixels, pw, ph);
    }
}

/// Sash's consent dialog (the Access portal, owner 2026-12-16): the polkit prompt's
/// dimmed overlay and card, the portal's own words for a screenshot request. Dark and
/// light at scale 1, dark at 1.5 and 2; no accessibility issue.
#[test]
fn the_consent_dialog() {
    use sash_shell::consent::{Asked, Consent};
    use sash_text::ClientText;
    let asked = Asked {
        title: ClientText::from("Allow Made-up Paint to Take Screenshots?"),
        subtitle: ClientText::from(
            "Made-up Paint wants to be able to take screenshots at any time.",
        ),
        body: ClientText::from(
            "This permission can be changed at any time from the privacy settings.",
        ),
        deny: Some(ClientText::from("Deny")),
        grant: Some(ClientText::from("Allow")),
    };
    let (w, h) = (900u32, 600u32);
    let draw = |c: &mut Consent, scale: f32| {
        let (pw, ph) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
        c.ui.set_scale(scale);
        View::configure(&mut c.ui, (pw, ph));
        let mut pixels = vec![0u8; (pw * ph * 4) as usize];
        let mut canvas = Canvas::new(&mut pixels, pw, ph, Rect::new(0, 0, pw as i32, ph as i32))
            .expect("canvas")
            .with_scale(scale);
        c.ui.draw(&mut canvas);
        (pixels, pw, ph)
    };
    let mut consent = Consent::new(Theme::dark(), &asked);
    let (pixels, pw, ph) = draw(&mut consent, 1.0);
    assert!(consent.ui.issues().is_empty(), "{:?}", consent.ui.issues());
    golden("consent-dark-x1", &pixels, pw, ph);
    for (scale, name) in [(1.5, "consent-dark-x1_5"), (2.0, "consent-dark-x2")] {
        let (pixels, pw, ph) = draw(&mut consent, scale);
        golden(name, &pixels, pw, ph);
    }
    let mut consent = Consent::new(Theme::light(), &asked);
    let (pixels, pw, ph) = draw(&mut consent, 1.0);
    golden("consent-light-x1", &pixels, pw, ph);
}

/// The screenshot tool's region selector over a made-up picture (stripes): the scrim
/// outside the selection, the accent edge, the hint pill. Dark and light.
#[test]
fn the_screenshot_selector() {
    use sash_shell::screenshot::Selector;
    use sash_ui::{
        Input, Pointer,
        app::{Screenshot, ScreenshotKind},
    };
    let (w, h) = (900u32, 600u32);
    let picture = Screenshot {
        id: 0,
        kind: ScreenshotKind::Region,
        width: w,
        height: h,
        pixels: (0..w * h)
            .flat_map(|i| {
                let band = ((i % w) / 60) as u8;
                [band * 16, 120, 255 - band * 16, 255]
            })
            .collect(),
        windows: Vec::new(),
    };
    for (theme, name) in [
        (Theme::dark(), "screenshot-selector-dark-x1"),
        (Theme::light(), "screenshot-selector-light-x1"),
    ] {
        let mut s = Selector::new(theme, picture.clone());
        s.configure((w, h));
        s.input(Input::Pointer(Pointer::Press { x: 200.0, y: 150.0 }));
        s.input(Input::Pointer(Pointer::Motion { x: 600.0, y: 420.0 }));
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
        s.ui.draw(&mut canvas);
        golden(name, &pixels, w, h);
    }
}

/// The screen sharing picker (owner, 2026-12-17; docs/design.md, "Screen sharing",
/// PROPOSAL): the consent dialog's overlay and card, the entire screen and two windows
/// to choose from (the screen chosen), Cancel and Share. Dark and light at scale 1,
/// dark at 1.5 and 2; no accessibility issue.
#[test]
fn the_cast_picker() {
    use sash_shell::cast_picker::{CastPicker, Offered};
    use sash_shell::screencast::{MONITOR, WINDOW};
    use sash_text::ClientText;
    let windows = [
        Offered {
            key: 1,
            title: ClientText::from("Quarterly slides"),
        },
        Offered {
            key: 2,
            title: ClientText::from("Terminal"),
        },
    ];
    let (w, h) = (900u32, 600u32);
    let draw = |c: &mut CastPicker, scale: f32| {
        let (pw, ph) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
        c.ui.set_scale(scale);
        View::configure(&mut c.ui, (pw, ph));
        let mut pixels = vec![0u8; (pw * ph * 4) as usize];
        let mut canvas = Canvas::new(&mut pixels, pw, ph, Rect::new(0, 0, pw as i32, ph as i32))
            .expect("canvas")
            .with_scale(scale);
        c.ui.draw(&mut canvas);
        (pixels, pw, ph)
    };
    let app = ClientText::from("org.example.Call");
    let mut picker = CastPicker::new(Theme::dark(), &app, MONITOR | WINDOW, &windows);
    let (pixels, pw, ph) = draw(&mut picker, 1.0);
    assert!(picker.ui.issues().is_empty(), "{:?}", picker.ui.issues());
    golden("cast-picker-dark-x1", &pixels, pw, ph);
    for (scale, name) in [(1.5, "cast-picker-dark-x1_5"), (2.0, "cast-picker-dark-x2")] {
        let (pixels, pw, ph) = draw(&mut picker, scale);
        golden(name, &pixels, pw, ph);
    }
    let mut picker = CastPicker::new(Theme::light(), &app, MONITOR | WINDOW, &windows);
    let (pixels, pw, ph) = draw(&mut picker, 1.0);
    golden("cast-picker-light-x1", &pixels, pw, ph);
}

/// The dock while the screen is shared: the indicator before the status button (the
/// danger tone, the desktop glyph), named; a click asks for its menu over it.
#[test]
fn the_dock_while_sharing() {
    let apps = apps();
    let loader = Rc::new(RefCell::new(fixture_icons()));
    for (name, theme) in [
        ("dock-sharing-dark-x1", Theme::dark()),
        ("dock-sharing-light-x1", Theme::light()),
    ] {
        let mut dock = Dock::new(theme, loader.clone(), dock::Side::Bottom);
        let mut windows = HashMap::new();
        windows.insert(1, win("t", "foot", dock::FOCUSED));
        let clock = Local {
            hour: 14,
            minute: 32,
            second: 0,
            weekday: 6,
            day: 7,
            month: 10,
            year: 2026,
        };
        dock.set_sharing(true);
        dock.update(&apps, &windows, false, Some(clock));
        let w = dock.width();
        let h = dock::HEIGHT as u32;
        View::configure(&mut dock.ui, (w, h));
        assert!(dock.ui.issues().is_empty(), "{:?}", dock.ui.issues());
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
        dock.ui.draw(&mut canvas);
        golden(name, &pixels, w, h);
        let node = dock.sharing_button().expect("the indicator");
        let r = dock.ui.tree().get(node).unwrap().rect();
        let (x, y) = (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2));
        for input in [
            sash_ui::Input::Pointer(sash_ui::input::Pointer::Motion { x, y }),
            sash_ui::Input::Pointer(sash_ui::input::Pointer::Press { x, y }),
            sash_ui::Input::Pointer(sash_ui::input::Pointer::Release { x, y }),
        ] {
            View::input(&mut dock.ui, input, std::time::Duration::ZERO);
        }
        assert_eq!(dock.take_events(), [dock::DockEvent::Sharing(r)]);
        // Sharing ends: the indicator goes.
        dock.set_sharing(false);
        dock.update(&apps, &windows, false, Some(clock));
        assert!(dock.sharing_button().is_none());
    }
}

/// Quick settings' Wi-Fi and Bluetooth lists (mockup 50; made-up names), dark and
/// light, and the Now playing card's rounded cover.
#[test]
fn the_quick_settings_lists() {
    use sash_shell::{
        popover::{Popover, Quick, QuickBluetooth, QuickWifi},
        system::{bluetooth, wifi},
    };
    use sash_text::ClientText;
    let network = |name: &str, strength, security, saved, active| wifi::Network {
        ssid: name.as_bytes().to_vec(),
        name: ClientText::from(name),
        strength,
        security,
        saved,
        active,
    };
    let networks = wifi::WifiState {
        metered: false,
        wifi: true,
        address: None,
        wired: None,
        enabled: true,
        hardware: true,
        link: wifi::Link::Connected,
        networks: vec![
            network("Hjem-5G", 90, wifi::Security::Personal, true, true),
            network("Hjem-2.4G", 80, wifi::Security::Personal, true, false),
            network("Gæstenet", 75, wifi::Security::Personal, true, false),
            network("Værksted", 50, wifi::Security::Personal, true, false),
            network("Nabo-Fiber", 60, wifi::Security::Personal, false, false),
            network("Cafe Linden guests", 55, wifi::Security::Open, false, false),
            network("Router-4F2A", 30, wifi::Security::Personal, false, false),
        ],
        bitrate: None,
        vpns: Vec::new(),
        hotspot: wifi::Hotspot::default(),
    };
    let device = |path: &str, name: &str, kind, connected, battery| bluetooth::Device {
        id: bluetooth::DeviceId::for_tests(path),
        name: Some(ClientText::from(name)),
        kind,
        connected,
        battery,
    };
    let devices = bluetooth::BluetoothState {
        powered: true,
        blocked: false,
        devices: vec![
            device(
                "/h",
                "Studio headphones",
                bluetooth::Kind::Audio,
                true,
                Some(80),
            ),
            device("/e", "Travel earbuds", bluetooth::Kind::Audio, false, None),
            device(
                "/k",
                "Desk keyboard",
                bluetooth::Kind::Keyboard,
                false,
                None,
            ),
            device("/m", "Desk mouse", bluetooth::Kind::Mouse, false, None),
            device("/p", "Alex's phone", bluetooth::Kind::Phone, false, None),
        ],
        discovering: true,
        nearby: vec![
            device(
                "/s",
                "Living room speaker",
                bluetooth::Kind::Audio,
                false,
                None,
            ),
            device("/t", "Bedroom TV", bluetooth::Kind::Display, false, None),
        ],
        alias: None,
    };
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let open = |name: &str| {
        let mut p = Popover::quick_settings(
            Theme::dark(),
            true,
            loader.clone(),
            Quick {
                dark: true,
                settings: true,
                wifi: Some(QuickWifi::from_state(&networks)),
                bluetooth: Some(QuickBluetooth::from_state(&devices)),
                ..Quick::default()
            },
        );
        p.set_lists(Some(&networks), Some(&devices));
        let (w, h) = p.size();
        View::configure(&mut p.ui, (w, h));
        let arrow =
            p.ui.semantics()
                .iter()
                .find(|s| matches!(s.name, Some(sash_ui::Text::Own(n)) if n == name))
                .map(|s| s.id)
                .expect("the arrow");
        p.ui.set_focus(Some(arrow));
        p.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
        p.handle();
        // No focus ring in the pictures.
        p.ui.set_focus(None);
        p
    };
    for (name, file) in [
        ("Wi-Fi networks", "quick-settings-wifi"),
        ("Bluetooth devices", "quick-settings-bluetooth"),
    ] {
        let mut p = open(name);
        let (w, h) = p.size();
        // The mockup: 377 x 490, the main panel's size.
        assert_eq!((w, h), (377, 490), "{file}");
        assert!(p.ui.issues().is_empty(), "{file}: every control is named");
        let pixels = draw_over_ink(&mut p.ui, w, h);
        golden(&format!("{file}-dark-x1"), &pixels, w, h);
        p.set_theme(Theme::light());
        let pixels = draw_over_ink(&mut p.ui, w, h);
        golden(&format!("{file}-light-x1"), &pixels, w, h);
    }

    // A new network's row opened for its password (the mockup: the panel grows to
    // 567), a made-up password typed.
    let mut p = open("Wi-Fi networks");
    let row = sash_ui::Text::from(ClientText::from("Nabo-Fiber"));
    let id =
        p.ui.semantics()
            .iter()
            .find(|s| s.focusable && s.name == Some(&row))
            .map(|s| s.id)
            .expect("the row");
    p.ui.set_focus(Some(id));
    p.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
    p.handle();
    p.input(
        sash_ui::Input::Text("correcthorse".into()),
        std::time::Duration::ZERO,
    );
    p.handle();
    // The focus ring has moved onto the field (it glides from the row).
    p.ui.advance(std::time::Duration::from_secs(1));
    let (w, h) = p.size();
    assert_eq!((w, h), (377, 567));
    assert!(p.ui.issues().is_empty());
    let pixels = draw_over_ink(&mut p.ui, w, h);
    golden("quick-settings-wifi-password-dark-x1", &pixels, w, h);

    // The Now playing card with a cover (a made-up picture: a diagonal ramp), its
    // corners rounded (8, PROPOSAL).
    let side = 64u32;
    let mut rgba = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            rgba.extend_from_slice(&[(x * 4) as u8, (y * 4) as u8, 200, 255]);
        }
    }
    let mut p = Popover::quick_settings(
        Theme::dark(),
        true,
        loader.clone(),
        Quick {
            dark: true,
            settings: true,
            ..Quick::default()
        },
    );
    p.set_media(Some(sash_shell::popover::QuickMedia {
        key: 1,
        title: ClientText::from("Night Drive"),
        artist: ClientText::from("Low Tide"),
        player: ClientText::from("Music"),
        icon: None,
        art: Some(std::sync::Arc::new(sash_shell::system::media::Art {
            rgba,
            side,
        })),
        playing: true,
        can_previous: true,
        can_next: true,
        can_play_pause: true,
    }));
    let (w, h) = p.size();
    let pixels = draw_over_ink(&mut p.ui, w, h);
    golden("quick-settings-cover-dark-x1", &pixels, w, h);
}

/// The screenshot tool (owner, 2026-12-19, mockup 56): over a made-up picture with two
/// windows, the bar in each mode (an area with its handles and size; the window under
/// the pointer; the whole screen; nothing drawn yet), the Options menu with a delay,
/// the countdown and the card. Dark and light at scale 1; no accessibility issue.
#[test]
fn the_screenshot_tool() {
    use sash_shell::dock::Side;
    use sash_shell::screenshot_tool::{
        Card, CardPicture, CardState, Control, Countdown, DockPlace, Mode, Remembered, Tool,
    };
    use sash_ui::{
        Input, Key, Pointer,
        app::{Screenshot, ScreenshotKind, ShotWindow},
    };
    let (w, h) = (1280u32, 800u32);
    let windows = vec![
        ShotWindow {
            identifier: "front".into(),
            rect: Rect::new(700, 120, 460, 360),
        },
        ShotWindow {
            identifier: "back".into(),
            rect: Rect::new(80, 60, 640, 520),
        },
    ];
    let pixels: Vec<u8> = (0..w * h)
        .flat_map(|i| {
            let (x, y) = ((i % w) as i32, (i / w) as i32);
            if windows[0].rect.contains(x, y) {
                [236, 239, 242, 255]
            } else if windows[1].rect.contains(x, y) {
                [40, 46, 52, 255]
            } else {
                let band = ((x + y) / 80) as u8;
                [30 + band * 6, 90, 140 - band * 4, 255]
            }
        })
        .collect();
    let picture = Screenshot {
        id: 0,
        kind: ScreenshotKind::Region,
        width: w,
        height: h,
        pixels,
        windows,
    };
    let dock = DockPlace {
        side: Side::Bottom,
        zone: 110,
    };
    let shot = |tool: &mut Tool| {
        tool.configure((w, h));
        let mut out = vec![0u8; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut out, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
        tool.ui.draw(&mut canvas);
        assert!(tool.ui.issues().is_empty(), "{:?}", tool.ui.issues());
        out
    };
    for (theme, mode) in [(Theme::dark(), "dark"), (Theme::light(), "light")] {
        let area = Remembered {
            area: Some(Rect::new(360, 200, 520, 300)),
            ..Remembered::default()
        };
        let mut tool = Tool::new(theme, picture.clone(), area, dock);
        golden(
            &format!("screenshot-tool-area-{mode}-x1"),
            &shot(&mut tool),
            w,
            h,
        );
        let mut tool = Tool::new(theme, picture.clone(), Remembered::default(), dock);
        tool.configure((w, h));
        tool.input(Input::Text("w".into()));
        tool.input(Input::Pointer(Pointer::Motion { x: 300.0, y: 300.0 }));
        assert_eq!(tool.mode(), Mode::Window);
        assert_eq!(tool.window().as_deref(), Some("back"));
        golden(
            &format!("screenshot-tool-window-{mode}-x1"),
            &shot(&mut tool),
            w,
            h,
        );
        // The Options menu by the keyboard, 3 seconds chosen and the menu opened again.
        let mut tool = Tool::new(theme, picture.clone(), Remembered::default(), dock);
        tool.configure((w, h));
        tool.input(Input::Text("s".into()));
        let (_, options) = tool.control(Control::Options).expect("options");
        let at = |r: Rect| ((r.x + r.w / 2) as f64, (r.y + r.h / 2) as f64);
        let (x, y) = at(options);
        tool.input(Input::Pointer(Pointer::Press { x, y }));
        tool.input(Input::Pointer(Pointer::Release { x, y }));
        assert!(tool.menu_open());
        let (_, three) = tool
            .control(Control::Delay(sash_shell::screenshot_tool::Delay::Three))
            .expect("3 s");
        let (x, y) = at(three);
        tool.input(Input::Pointer(Pointer::Press { x, y }));
        tool.input(Input::Pointer(Pointer::Release { x, y }));
        assert!(!tool.menu_open());
        golden(
            &format!("screenshot-tool-screen-{mode}-x1"),
            &shot(&mut tool),
            w,
            h,
        );
        let (_, options) = tool.control(Control::Options).expect("options");
        let (x, y) = at(options);
        tool.input(Input::Pointer(Pointer::Press { x, y }));
        tool.input(Input::Pointer(Pointer::Release { x, y }));
        tool.input(Input::Pointer(Pointer::Motion { x: 2.0, y: 2.0 }));
        assert!(tool.menu_open());
        golden(
            &format!("screenshot-tool-menu-{mode}-x1"),
            &shot(&mut tool),
            w,
            h,
        );
        tool.input(Input::Key(Key::Escape));
        assert!(!tool.menu_open(), "Escape closes the menu first");
        // Nothing drawn yet: the whole picture dark.
        let mut tool = Tool::new(theme, picture.clone(), Remembered::default(), dock);
        golden(
            &format!("screenshot-tool-empty-{mode}-x1"),
            &shot(&mut tool),
            w,
            h,
        );
        // The countdown and the card, each on its own surface.
        let mut countdown = Countdown::new(theme, 3);
        let (cw, ch) = countdown.size();
        let out = draw_over_ink(&mut countdown.ui, cw, ch);
        assert!(
            countdown.ui.issues().is_empty(),
            "{:?}",
            countdown.ui.issues()
        );
        golden(&format!("screenshot-countdown-{mode}-x1"), &out, cw, ch);
        let small = CardPicture::new(&picture.pixels, w, h, (432, 267));
        let slot = CardPicture::slot_width(w, h);
        let mut card = Card::new(
            theme,
            Rc::new(small),
            slot,
            CardState::Saved { copied: true },
        );
        let (cw, ch) = card.size();
        let out = draw_over_ink(&mut card.ui, cw, ch);
        assert!(card.ui.issues().is_empty(), "{:?}", card.ui.issues());
        golden(&format!("screenshot-card-{mode}-x1"), &out, cw, ch);
    }
}

/// The menu on your name (mockup 61): the account row, Lock, Log out, the others.
#[test]
fn the_account_menu() {
    use sash_shell::{
        menu::{Action, Menu},
        system::people::Person,
    };
    let person = |name: &str, initials: &str, session: Option<&str>| Person {
        name: name.into(),
        initials: initials.into(),
        picture: None,
        session: session.map(str::to_owned),
    };
    let others = [person("maya", "M", Some("7")), person("sam", "S", None)];
    let light = Theme::with(sash_theme::Mode::Light, sash_theme::Accent::Teal);
    let cases = [
        (
            "account-menu-dark",
            Theme::dark(),
            1.0,
            "Alex Doe",
            &others[..],
            (208, 244),
        ),
        (
            "account-menu-dark-x2",
            Theme::dark(),
            2.0,
            "Alex Doe",
            &others[..],
            (208, 244),
        ),
        (
            "account-menu-light",
            light,
            1.0,
            "Alex Doe",
            &others[..],
            (208, 244),
        ),
        (
            "account-menu-alone-long-dark",
            Theme::dark(),
            1.0,
            "Alexandria Featherstonehaugh",
            &others[..0],
            (208, 144),
        ),
    ];
    for (file, theme, scale, name, others, size) in cases {
        let loader = Rc::new(RefCell::new(IconLoader::system()));
        let mut menu = Menu::for_account(theme, &loader, name, None, others);
        let (w, h) = menu.size();
        let (pw, ph) = ((w as f32 * scale) as u32, (h as f32 * scale) as u32);
        menu.ui.set_scale(scale);
        View::configure(&mut menu.ui, (pw, ph));
        assert!(menu.ui.issues().is_empty(), "{:?}", menu.ui.issues());
        let mut pixels = vec![0u8; (pw * ph * 4) as usize];
        let mut canvas = Canvas::new(&mut pixels, pw, ph, Rect::new(0, 0, pw as i32, ph as i32))
            .expect("canvas")
            .with_scale(scale);
        menu.ui.draw(&mut canvas);
        golden(file, &pixels, pw, ph);
        assert_eq!((w, h), size);
        // Enter on the first row: Settings.
        menu.ui.key(sash_ui::Key::Enter, std::time::Duration::ZERO);
        let outcome = menu.take();
        assert_eq!(outcome.actions, [Action::Users]);
        assert!(outcome.close);
    }
}

/// "Log out with unsaved work?": the apps still open, Cancel focused; more than five
/// are counted.
#[test]
fn the_log_out_question() {
    use sash_shell::logout::{Answer, Open, Question};
    let open = |n: usize| -> Vec<Open> {
        let loader = Rc::new(RefCell::new(IconLoader::system()));
        (0..n)
            .map(|i| Open {
                icon: sash_ui::icon::SymbolIcon::new(loader.clone(), sash_ui::icon::Symbol::App),
                app: "Text Editor".into(),
                title: sash_ui::Text::Client(format!("notes-{i}.md").as_str().into()),
            })
            .collect()
    };
    let light = Theme::with(sash_theme::Mode::Light, sash_theme::Accent::Teal);
    for (file, theme, n) in [
        ("log-out-dark", Theme::dark(), 2),
        ("log-out-light", light, 2),
        ("log-out-many-dark", Theme::dark(), 9),
    ] {
        let (w, h) = (700u32, 560u32);
        let mut question = Question::new(theme);
        question.set(open(n));
        View::configure(&mut question.ui, (w, h));
        assert!(
            question.ui.issues().is_empty(),
            "{:?}",
            question.ui.issues()
        );
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
        question.ui.draw(&mut canvas);
        golden(file, &pixels, w, h);
        let now = std::time::Duration::ZERO;
        question.ui.key(sash_ui::Key::Enter, now);
        assert_eq!(question.handle(), Some(Answer::Cancel));
        question.ui.key(sash_ui::Key::Right, now);
        question.ui.key(sash_ui::Key::Enter, now);
        assert_eq!(question.handle(), Some(Answer::LogOut));
        question.ui.key(sash_ui::Key::Escape, now);
        assert_eq!(question.handle(), Some(Answer::Cancel));
    }
}

/// The emoji picker (docs/design.md, "EMOJI PICKER (mockup 68)"), dark and light: the
/// list with the skin tones open, a search, nothing found, a name and the characters.
/// The emoji themselves need Noto Color Emoji: without it these are skipped, visibly.
#[test]
fn the_emoji_picker() {
    use sash_shell::emoji::{
        Language, List,
        store::Store,
        view::{Picker, SIZE},
    };
    use sash_ui::{Input, Key, Modifiers};
    let mut text = sash_text::TextStack::new();
    if !text.has_emoji("\u{1f389}") {
        eprintln!("the_emoji_picker: skipped: font not installed (Noto Color Emoji)");
        return;
    }
    let now = std::time::Duration::ZERO;
    let alt = Modifiers {
        alt: true,
        ..Modifiers::default()
    };
    for (mode, theme) in [("dark", Theme::dark()), ("light", Theme::light())] {
        let shot = |name: &str, p: &mut Picker, scale: f32| {
            let (w, h) = (
                (SIZE.0 as f32 * scale).round() as u32,
                (SIZE.1 as f32 * scale).round() as u32,
            );
            p.ui.set_scale(scale);
            p.configure((w, h));
            let mut pixels = vec![0u8; (w * h * 4) as usize];
            let all = Rect::new(0, 0, w as i32, h as i32);
            let mut canvas = Canvas::new(&mut pixels, w, h, all)
                .expect("canvas")
                .with_scale(scale);
            p.ui.draw(&mut canvas);
            golden(&format!("emoji-{name}-{mode}"), &pixels, w, h);
            assert!(
                p.ui.layout_issues().is_empty(),
                "{:?}",
                p.ui.layout_issues()
            );
        };
        let open = || {
            let mut store = Store::default();
            for (i, e) in ["🎉", "👋", "✅", "😂", "🇩🇰"].into_iter().enumerate() {
                store.picked(e, i as i64);
            }
            store.set_tone("👋", 2);
            let icons = Rc::new(RefCell::new(fixture_icons()));
            let list = List::new(|_| true);
            // Opaque: no blur stands behind a picture.
            let mut p = Picker::new(theme, false, icons, list, store, Language::English);
            p.configure(SIZE);
            p
        };
        let say = |p: &mut Picker, t: &str| p.input(Input::Text(t.into()), alt, now);
        let mut p = open();
        shot("open-x1", &mut p, 1.0);
        p.show_label();
        shot("name-x1", &mut p, 1.0);
        let mut p = open();
        p.input(Input::Key(Key::Tab), Modifiers::default(), now);
        p.input(Input::Key(Key::Tab), Modifiers::default(), now);
        p.input(Input::Key(Key::Down), alt, now);
        shot("tones-x15", &mut p, 1.5);
        let mut p = open();
        say(&mut p, "heart");
        shot("search-x1", &mut p, 1.0);
        let mut p = open();
        say(&mut p, "spreadsheet");
        shot("nothing-x1", &mut p, 1.0);
        let mut p = open();
        p.input(Input::Key(Key::BackTab), Modifiers::default(), now);
        shot("characters-x1", &mut p, 1.0);
    }
}
