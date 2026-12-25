// SPDX-License-Identifier: Apache-2.0

//! From the login screen to the desktop without a jump (owner, 2026-12-25): the picture the
//! login screen ends on and the one the user's own shell draws over the desktop are the same
//! pixels, none allowed to differ, for every kind of look, at scales 1, 1.5 and 2. Nothing
//! goes from one to the other: both read what the user's shell shared (a scratch folder;
//! never /var/lib/sash).
//!
//! One test: the clock's form and the font's size are the process's, and this file is a
//! process of its own.

use std::{path::Path, time::Duration};

use sash_shell::{
    apps::Apps,
    greeter::{
        Greeter,
        data::{Account, Session},
    },
    lock_presets::Preset,
    lockscreen::Shown,
    login_background, login_look,
    shell::Shell,
};
use sash_text::ClientText;
use sash_ui::{
    Canvas, Input, Rect,
    app::{App, Ctl, Event, SurfaceId},
};

const LOGICAL: (u32, u32) = (1280, 800);
const WAKE: u64 = 54;

/// (name, preset, settings, a picture is shared)
type Case = (
    &'static str,
    &'static str,
    &'static [(&'static str, &'static str)],
    bool,
);
const CASES: [Case; 5] = [
    ("nothing chosen", "desktop=on", &[], false),
    (
        "light stand-in, no date",
        "date=off",
        &[("appearance", "light"), ("accent", "blue")],
        false,
    ),
    (
        "widgets and a picture",
        "places=calendar:left:0:0:2:2,clock:right:0:0:3:1:Asia/Tokyo;Europe/London",
        &[],
        true,
    ),
    (
        "middle, 12 hours",
        "places=calendar:right:1:0:2:2|clock=middle",
        &[("clock.24_hour", "off")],
        true,
    ),
    (
        "bottom left, large text",
        "clock=bottom-left|notifications=hidden",
        &[("font.size", "15")],
        true,
    ),
];

fn paint(px: (u32, u32), scale: f32, draw: impl FnOnce(&mut Canvas)) -> Vec<u8> {
    let mut pixels = vec![0u8; (px.0 * px.1 * 4) as usize];
    let area = Rect::new(0, 0, px.0 as i32, px.1 as i32);
    let mut canvas = Canvas::new(&mut pixels, px.0, px.1, area)
        .expect("canvas")
        .with_scale(scale);
    draw(&mut canvas);
    pixels
}

fn detailed((w, h): (u32, u32)) -> Vec<u8> {
    let at = |x: u32, y: u32| {
        let k = ((x / 24 + y / 24) % 2 * 40) as u8;
        [
            40 + (x * 80 / w) as u8 + k,
            70 + (y * 80 / h) as u8,
            90 + k,
            255,
        ]
    };
    (0..h)
        .flat_map(|y| (0..w).flat_map(move |x| at(x, y)))
        .collect()
}

/// The login screen's picture in the password view, and the one it ends on.
fn login(dir: &Path, uid: u32, px: (u32, u32), scale: f32) -> [Vec<u8>; 2] {
    let account = Account {
        name: "alex".into(),
        real: "Alex Example".into(),
        uid,
    };
    let session = Session {
        id: "sash.desktop".into(),
        name: ClientText::from("Sash"),
        cmd: vec!["/usr/bin/sash-wm".into()],
    };
    let mut g = Greeter::new(vec![account], vec![session], None, None)
        .with_clock(Shown::clock)
        .with_stay(true)
        .with_backgrounds(Some(dir.to_owned()));
    let mut ctl = Ctl::detached();
    g.start(&mut ctl);
    let surface = g.surface().unwrap();
    ctl.set_scale_for_tests(surface, f64::from(scale));
    let size = LOGICAL;
    g.event(Event::Configured { surface, size }, &mut ctl);
    paint(px, scale, |c| g.draw(surface, c));
    let input = Input::Text("w".into());
    let now = ctl.now();
    g.event(
        Event::Input {
            surface,
            input,
            now,
        },
        &mut ctl,
    );
    g.frame(surface, now + Duration::from_secs(2), &mut ctl);
    let password = paint(px, scale, |c| g.draw(surface, c));
    g.leave_for_tests(&mut ctl);
    g.frame(surface, ctl.now() + Duration::from_secs(1), &mut ctl);
    [password, paint(px, scale, |c| g.draw(surface, c))]
}

/// The user's own shell, told its settings as sash-wm does before `start`.
fn shell(
    dir: &Path,
    uid: u32,
    settings: &[(&str, &str)],
    scale: f32,
) -> (Shell, Ctl, Vec<SurfaceId>) {
    let mut shell = Shell::new(Apps::from_entries(Vec::new()), None).with_arrival(dir, uid);
    let mut ctl = Ctl::detached();
    let (logical, scale) = (format!("{}x{}", LOGICAL.0, LOGICAL.1), scale.to_string());
    let display = [
        ("monitors.primary", "X-1"),
        ("monitor.X-1.scale", &scale),
        ("monitor.X-1.logical", &logical),
    ];
    for (key, value) in display.iter().chain(settings) {
        let (key, value) = (key.to_string(), value.to_string());
        shell.event(Event::Setting { key, value }, &mut ctl);
    }
    shell.event(Event::SettingsDone, &mut ctl);
    shell.start(&mut ctl);
    for _ in 0..1000 {
        shell.event(Event::Woken { tag: WAKE }, &mut ctl);
        if !shell.arrival_surfaces().is_empty() || !shell.is_arriving() {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let surfaces = shell.arrival_surfaces();
    (shell, ctl, surfaces)
}

#[test]
fn the_desktop_starts_with_the_login_screens_last_picture() {
    let dir = std::env::temp_dir().join(format!("sash-to-desktop-{}", std::process::id()));
    let uid = login_background::own_uid().unwrap();
    for (name, preset, settings, picture) in CASES {
        for scale in [1.0f32, 1.5, 2.0] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let px = sash_ui::app::buffer_size(LOGICAL, f64::from(scale));
            let chosen = settings
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            let look = login_look::LoginLook::of(&chosen, &Preset::parse(preset).unwrap());
            login_look::share(&dir, uid, &look.text()).unwrap();
            if picture {
                login_background::share_pixels(&dir, uid, &detailed(px), px).unwrap();
            }
            // Again only if the minute turned between the two.
            for attempt in 0.. {
                let minute = Shown::clock();
                sash_ui::clock::set_24_hour(true);
                sash_ui::tree::set_font_size(sash_ui::tree::BASE_FONT_SIZE);
                let [password, last] = login(&dir, uid, px, scale);
                let (mut shell, mut ctl, surfaces) = shell(&dir, uid, settings, scale);
                let [surface] = surfaces[..] else {
                    panic!("{name}: one display, one surface: {surfaces:?}");
                };
                let size = LOGICAL;
                shell.event(Event::Configured { surface, size }, &mut ctl);
                let first = paint(px, scale, |c| shell.draw(surface, c));
                let now = Shown::clock();
                if attempt == 0 && (now.time, now.date) != (minute.time, minute.date) {
                    continue;
                }
                let off = first.chunks(4).zip(last.chunks(4)).filter(|(a, b)| a != b);
                assert_eq!(off.count(), 0, "{name} x{scale}: pixels that differ");
                assert!(password != last, "{name}: the field faded out");
                // sash-wm has it: nothing is kept.
                shell.event(Event::Closed { surface }, &mut ctl);
                assert!(!shell.is_arriving());
                break;
            }
        }
    }
    // Animations off (the user's own): none is made.
    std::fs::write(
        dir.join(uid.to_string()).join("look"),
        "effects.animations=off\n",
    )
    .unwrap();
    let (shell_off, _, surfaces) = shell(&dir, uid, &[], 1.0);
    assert!(!shell_off.is_arriving() && surfaces.is_empty());
    // Nothing known of the display: given up at once.
    let _ = std::fs::remove_dir_all(&dir);
    let mut blind = Shell::new(Apps::from_entries(Vec::new()), None).with_arrival(&dir, uid);
    assert!(blind.is_arriving());
    blind.start(&mut Ctl::detached());
    assert!(!blind.is_arriving());
}

/// What it costs on a 5120 x 1440 display: `cargo test --release -p sash-shell --test
/// login_to_desktop -- --ignored --nocapture cost`.
#[test]
#[ignore = "a measurement, run by hand"]
fn cost() {
    use std::time::Instant;
    const PX: (u32, u32) = (5120, 1440);
    let dir = std::env::temp_dir().join(format!("sash-to-desktop-cost-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let uid = login_background::own_uid().unwrap();
    let preset = Preset::parse("desktop=on").unwrap();
    let look = login_look::LoginLook::of(&Default::default(), &preset);
    login_look::share(&dir, uid, &look.text()).unwrap();
    login_background::share_pixels(&dir, uid, &detailed(PX), PX).unwrap();
    let account = Account {
        name: "alex".into(),
        real: "Alex Example".into(),
        uid,
    };
    let session = Session {
        id: "sash.desktop".into(),
        name: ClientText::from("Sash"),
        cmd: vec!["/usr/bin/sash-wm".into()],
    };
    let mut g = Greeter::new(vec![account], vec![session], None, None)
        .with_stay(true)
        .with_backgrounds(Some(dir.clone()));
    let mut ctl = Ctl::detached();
    g.start(&mut ctl);
    let surface = g.surface().unwrap();
    g.event(Event::Configured { surface, size: PX }, &mut ctl);
    paint(PX, 1.0, |c| g.draw(surface, c));
    let (input, now) = (Input::Text("w".into()), ctl.now());
    g.event(
        Event::Input {
            surface,
            input,
            now,
        },
        &mut ctl,
    );
    g.frame(surface, now + Duration::from_secs(2), &mut ctl);
    paint(PX, 1.0, |c| g.draw(surface, c));
    let t = Instant::now();
    g.leave_for_tests(&mut ctl);
    println!("login screen: the two pictures {:?}", t.elapsed());
    let mut canvas = vec![0u8; (PX.0 * PX.1 * 4) as usize];
    let all = Rect::new(0, 0, PX.0 as i32, PX.1 as i32);
    for ms in [20, 60, 100, 200] {
        g.frame(surface, ctl.now() + Duration::from_millis(ms), &mut ctl);
        let mut canvas = Canvas::new(&mut canvas, PX.0, PX.1, all).unwrap();
        let t = Instant::now();
        g.draw(surface, &mut canvas);
        println!("login screen: a whole frame of the fade {:?}", t.elapsed());
    }
    let t = Instant::now();
    let shared = login_background::find(&dir, uid).unwrap();
    assert!(shared.draw(PX).is_some());
    println!(
        "shell: the picture decoded (its own thread) {:?}",
        t.elapsed()
    );
    let mut shell = Shell::new(Apps::from_entries(Vec::new()), None).with_arrival(&dir, uid);
    let logical = format!("{}x{}", PX.0, PX.1);
    for (key, value) in [
        ("monitors.primary", "X-1"),
        ("monitor.X-1.scale", "1"),
        ("monitor.X-1.logical", &logical),
    ] {
        let (key, value) = (key.to_string(), value.to_string());
        shell.event(Event::Setting { key, value }, &mut ctl);
    }
    let mut ctl = Ctl::detached();
    shell.start(&mut ctl);
    while shell.arrival_surfaces().is_empty() {
        shell.event(Event::Woken { tag: WAKE }, &mut ctl);
        std::thread::sleep(Duration::from_millis(1));
    }
    let surface = shell.arrival_surfaces()[0];
    shell.event(Event::Configured { surface, size: PX }, &mut ctl);
    let mut canvas = Canvas::new(&mut canvas, PX.0, PX.1, all).unwrap();
    let t = Instant::now();
    shell.draw(surface, &mut canvas);
    println!("shell: its one frame {:?}", t.elapsed());
    let _ = std::fs::remove_dir_all(&dir);
}
