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
    }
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
    let apps = apps();
    let loader = Rc::new(RefCell::new(IconLoader::system()));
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
    let w = dock.width();
    let h = dock::HEIGHT as u32;
    View::configure(&mut dock.ui, (w, h));
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas =
        Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
    dock.ui.draw(&mut canvas);
    golden("dock-dark-x1", &pixels, w, h);
}

#[test]
fn the_launcher() {
    use sash_shell::{launcher::Launcher, recent_files};
    let apps = apps();
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut launcher = Launcher::new(Theme::dark(), loader);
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
}

/// A dock tile's menu (owner, 2026-12-12), dark and light: two windows of the app
/// (one minimized, under its header), New window, Unpin, Move right, Close all.
#[test]
fn the_dock_menu() {
    use sash_shell::menu::Menu;
    let apps = apps();
    let foot = apps.pinned[0];
    let a = Win {
        focused_at: 2,
        ..win("Build log", "foot", dock::FOCUSED)
    };
    let b = Win {
        focused_at: 1,
        ..win("Notes", "foot", dock::MINIMIZED)
    };
    for (name, theme) in [
        ("menu-dark-x1", Theme::dark()),
        (
            "menu-light-x1",
            Theme::with(sash_theme::Mode::Light, sash_theme::Accent::Teal),
        ),
    ] {
        let mut menu = Menu::for_app(theme, &apps, foot, &[&a, &b], Some((0, 2)), false);
        let (w, h) = menu.size();
        View::configure(&mut menu.ui, (w, h));
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
        menu.ui.draw(&mut canvas);
        golden(name, &pixels, w, h);
    }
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
            wifi: None,
            bluetooth: None,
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
        },
    );
    let pixels = draw_over_ink(&mut sound.ui, w, h);
    golden("quick-settings-sound-dark-x1", &pixels, w, h);
    sound.ui.set_theme(Theme::light());
    let pixels = draw_over_ink(&mut sound.ui, w, h);
    golden("quick-settings-sound-light-x1", &pixels, w, h);
    quick.ui.set_theme(Theme::light());
    let pixels = draw_over_ink(&mut quick.ui, w, h);
    golden("quick-settings-light-x1", &pixels, w, h);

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

    // The notification list (B4b; made-up content): four, so three and a second page.
    let note =
        |id: u32, app: &str, summary: &str, body: &str, time: &str| sash_shell::popover::ListItem {
            id,
            app: sash_text::ClientText::from(app),
            summary: sash_text::ClientText::from(summary),
            body: sash_text::ClientText::from(body),
            time: Some(time.to_owned()),
            icon: sash_shell::notifications::NoteIcon::None,
        };
    calendar.set_notes(vec![
        note(4, "Mail", "Alex Doe", "Lunch at noon?", "14:30"),
        note(3, "Calendar", "Stand-up in 10 minutes", "", "14:20"),
        note(
            2,
            "Updates",
            "Updates installed",
            "Restart to finish",
            "13:05",
        ),
        note(1, "Mail", "Alex Doe", "The plan, attached", "09:12"),
    ]);
    assert!(calendar.ui.issues().is_empty(), "every control is named");
    let (w, h) = calendar.size();
    let pixels = draw_over_ink(&mut calendar.ui, w, h);
    golden("calendar-notifications-dark-x1", &pixels, w, h);
    calendar.ui.set_theme(Theme::light());
    let pixels = draw_over_ink(&mut calendar.ui, w, h);
    golden("calendar-notifications-light-x1", &pixels, w, h);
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

/// A notification banner (made-up content; the icon is image-data, so no theme is
/// needed): the header with the time given, the summary, a body wrapped to two lines,
/// Open and Reply. Dark and light at scale 1, dark at 2.
#[test]
fn a_notification_banner() {
    use sash_shell::notifications::{Note, Request, banner::Banner};
    use zbus::zvariant::{OwnedValue, Value};
    let mut pixels = Vec::new();
    for y in 0..32u8 {
        for x in 0..32u8 {
            pixels.extend_from_slice(&[94, 196 - y * 2, 190 - x * 2, 255]);
        }
    }
    let image = OwnedValue::try_from(Value::from((
        32i32, 32i32, 128i32, true, 8i32, 4i32, pixels,
    )))
    .expect("image-data");
    let note = Note::new(
        1,
        Request {
            app_name: "Mail".into(),
            app_icon: String::new(),
            summary: "Alex Doe".into(),
            body: "Lunch at noon by the harbour? I booked a table for four, so bring \
                   whoever wants to come along and we can talk about the plan there."
                .into(),
            actions: ["default", "Open", "reply", "Reply"]
                .map(String::from)
                .to_vec(),
            hints: HashMap::from([("image-data".to_owned(), image)]),
            expire_timeout: -1,
        },
        0,
    );
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut banner = Banner::with_time(Theme::dark(), true, loader, &note, Some("14:05".into()));
    let (w, h) = banner.size();
    let pixels = draw_over_ink(&mut banner.ui, w, h);
    assert!(banner.ui.issues().is_empty(), "every control is named");
    golden("notification-dark-x1", &pixels, w, h);
    banner.ui.set_theme(Theme::light());
    let pixels = draw_over_ink(&mut banner.ui, w, h);
    golden("notification-light-x1", &pixels, w, h);
    banner.ui.set_theme(Theme::dark());
    banner.ui.set_scale(2.0);
    let (w2, h2) = (w * 2, h * 2);
    View::configure(&mut banner.ui, (w2, h2));
    let mut pixels = vec![0u8; (w2 * h2 * 4) as usize];
    let mut canvas = Canvas::new(&mut pixels, w2, h2, Rect::new(0, 0, w2 as i32, h2 as i32))
        .expect("canvas")
        .with_scale(2.0);
    banner.ui.draw(&mut canvas);
    golden("notification-dark-x2", &pixels, w2, h2);
}

/// The tray capsule (mockup 09; CLAUDE.md, "The tray"): three items (made-up
/// pictures: a teal disc, a blue square, a white ring) with the chevron, dark and light.
#[test]
fn the_dock_with_the_tray() {
    use sash_shell::{
        dock::TrayTile,
        notifications::{NoteIcon, banner::note_icon},
    };
    use sash_ui::Text;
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
    let pictures = [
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
    ];
    for (theme, name) in [
        (Theme::dark(), "dock-tray-dark-x1"),
        (Theme::light(), "dock-tray-light-x1"),
    ] {
        let apps = apps();
        let loader = Rc::new(RefCell::new(IconLoader::system()));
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
        dock.set_tray(tiles, true);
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
        // The capsule: 116 wide (8 + 13 + 3 x (8 + 21) + 8) and 34 high, 17 past the
        // last tile's gap and 25 from the network glyph.
        let (items, chevron) = dock.tray_rects();
        let chevron = chevron.expect("the chevron");
        assert_eq!(chevron.x - 8, items[2].1.x + 21 + 8 - 116);
        golden(name, &pixels, w, h);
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
        dock.set_tray(tiles, true);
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
        let mut menu = Menu::for_tray_menu(Theme::dark(), &loader, 1, level, nested);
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
