// SPDX-License-Identifier: Apache-2.0

//! The login screen is the lock screen (owner, 2026-12-23: "it should look identical"):
//! for the same preset, picture and time, with one person and one session, both draw
//! exactly the same pixels, in the first view and in the password view, at scales 1 and
//! 2. The look goes through the file the shell shares (a scratch folder; never
//! /var/lib/sash), so what is not shared shows here.
//!
//! SASH_LOOK_OUT=<dir> also writes both as pictures, to look at.
//!
//! One test: the clock's form and the font's size are the process's, and this file is a
//! process of its own.

use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use sash_shell::{
    greeter::{
        Greeter,
        data::{Account, Session},
    },
    lock_presets::Preset,
    lockscreen::{
        LockScreen, Message, Mode, Shown, Status, Wallpaper, blur_picture, colour_picture,
    },
    login_background, login_look,
};
use sash_text::ClientText;
use sash_ui::{
    Canvas, Input, Rect,
    app::{App, Ctl, Event},
    icon::IconLoader,
};

/// Wide enough for the three places.
const LOGICAL: (u32, u32) = (1920, 1080);
/// Wednesday 23 December 2026, 13:32 UTC.
const EPOCH: i64 = 1_798_032_720;

/// What the user has chosen in one case.
struct Case {
    name: &'static str,
    preset: &'static str,
    settings: &'static [(&'static str, &'static str)],
    picture: Picture,
}

enum Picture {
    /// None made (the stand-in in the user's theme).
    None,
    Drawn,
    Blurred,
    Colour,
}

const CASES: [Case; 7] = [
    Case {
        name: "nothing-chosen",
        preset: "desktop=on",
        settings: &[],
        picture: Picture::None,
    },
    Case {
        name: "light-blue-stand-in",
        preset: "date=off",
        settings: &[("appearance", "light"), ("accent", "blue")],
        picture: Picture::None,
    },
    Case {
        name: "purple-accent",
        preset: "desktop=on",
        settings: &[("accent", "purple")],
        picture: Picture::Drawn,
    },
    Case {
        name: "widgets-top",
        preset: "places=calendar:left:0:0:2:2,clock:right:0:0:3:1:Asia/Tokyo;Europe/London;America/New_York",
        settings: &[],
        picture: Picture::Drawn,
    },
    Case {
        name: "middle-blurred-12-hours",
        preset: "places=clock:left:0:0:2:1:Europe/Paris;Asia/Kolkata,calendar:right:1:0:2:2|clock=middle",
        settings: &[("clock.24_hour", "off")],
        picture: Picture::Blurred,
    },
    Case {
        name: "bottom-left-large-text",
        preset: "places=music:centre:0:0:2:1,calendar:right:0:0:2:2|clock=bottom-left|notifications=hidden",
        settings: &[("font.size", "15")],
        picture: Picture::Drawn,
    },
    Case {
        name: "old-row-colour",
        preset: "widgets=calendar:2:0,clock:2:2|date=off",
        settings: &[],
        picture: Picture::Colour,
    },
];

/// A picture with detail everywhere (the glass over it blurs it).
fn drawn((w, h): (u32, u32)) -> Vec<u8> {
    let mut out = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let (u, v) = (x * 255 / w, y * 255 / h);
            let ring = ((x / 24) + (y / 24)).is_multiple_of(2);
            let k = if ring { 40 } else { 0 };
            out.extend([
                (40 + u / 3 + k) as u8,
                (70 + v / 3) as u8,
                (150 - v / 3 + k) as u8,
                255,
            ]);
        }
    }
    out
}

/// Only the picture, at its size in pixels.
fn picture(case: &Case, px: (u32, u32), scale: f32) -> Option<Vec<u8>> {
    match case.picture {
        Picture::None => None,
        Picture::Drawn => Some(drawn(px)),
        Picture::Blurred => Some(blur_picture(&drawn(px), px, 21.0 * scale)),
        Picture::Colour => Some(colour_picture(sash_theme::LOCK_COLOUR_TEAL, px)),
    }
}

fn canvas(px: (u32, u32), scale: f32, draw: impl FnOnce(&mut Canvas)) -> Vec<u8> {
    let mut pixels = vec![0u8; (px.0 * px.1 * 4) as usize];
    let area = Rect::new(0, 0, px.0 as i32, px.1 as i32);
    let mut canvas = Canvas::new(&mut pixels, px.0, px.1, area)
        .expect("canvas")
        .with_scale(scale);
    draw(&mut canvas);
    pixels
}

/// The lock screen as the shell makes it for the preset (shell/lock.rs, `lock_now`):
/// each view drawn at rest.
fn lock_views(
    case: &Case,
    preset: &Preset,
    paper: Option<&[u8]>,
    px: (u32, u32),
    scale: f32,
) -> Vec<Vec<u8>> {
    let shown = |message| Shown {
        status: Status {
            layout: Some("DK".into()),
            wifi: None,
            muted: None,
        },
        initial: "A".into(),
        message,
        ..Shown::clock_at(EPOCH)
    };
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut s = LockScreen::with_look(loader, shown(None), preset.look());
    s.set_preset(preset);
    s.ui.set_scale(scale);
    s.configure(px);
    let get = |key| {
        case.settings
            .iter()
            .find(|(k, _)| *k == key)
            .map(|(_, v)| *v)
    };
    s.set_accent(login_look::accent_of(get("accent")));
    let theme = login_look::theme_of(get("appearance"), get("accent"));
    let (from, to) = sash_shell::wallpaper::stand_in(theme.tokens);
    let draw = |s: &mut LockScreen| {
        canvas(px, scale, |c| {
            let wallpaper = match paper {
                Some(p) => Wallpaper::Pixels(p, px),
                None => Wallpaper::StandIn(from, to),
            };
            s.draw(c, wallpaper);
        })
    };
    let idle = draw(&mut s);
    let woke = s.take(Input::Text("w".into()), Duration::from_secs(1));
    assert!(woke.woke);
    s.update(shown(None));
    let password = draw(&mut s);
    s.update(shown(Some(Message::LoginUnavailable)));
    let message = draw(&mut s);
    vec![idle, password, message]
}

/// The greeter for the same person, from what their shell shared in `dir`.
fn login_views(dir: &Path, uid: u32, px: (u32, u32), scale: f32) -> Vec<Vec<u8>> {
    let mut g = Greeter::new(
        vec![Account {
            name: "alex".into(),
            real: "Alex Example".into(),
            uid,
        }],
        vec![Session {
            id: "sash.desktop".into(),
            name: ClientText::from("Sash"),
            cmd: vec!["/usr/bin/sash-wm".into()],
        }],
        None,
        None,
    )
    .with_animations(false)
    .with_clock(|| Shown::clock_at(EPOCH))
    .with_backgrounds(Some(dir.to_owned()));
    let mut ctl = Ctl::detached();
    g.start(&mut ctl);
    let surface = g.surface().unwrap();
    g.screen.as_mut().unwrap().ui.set_scale(scale);
    g.event(Event::Configured { surface, size: px }, &mut ctl);
    let draw = |g: &mut Greeter| canvas(px, scale, |c| g.draw(surface, c));
    // With no daemon it says so; the idle view shows no message.
    let idle = draw(&mut g);
    let now = ctl.now();
    g.event(
        Event::Input {
            surface,
            input: Input::Text("w".into()),
            now,
        },
        &mut ctl,
    );
    assert_eq!(g.screen.as_ref().unwrap().mode(), Mode::Active);
    let message = draw(&mut g);
    let mut quiet = g.shown();
    assert!(matches!(quiet.message, Some(Message::LoginUnavailable)));
    quiet.message = None;
    g.screen.as_mut().unwrap().update(quiet);
    let password = draw(&mut g);
    vec![idle, password, message]
}

fn save(dir: &Path, name: &str, pixels: &[u8], (w, h): (u32, u32)) {
    let png = sash_ui::wallpaper::encode_png(pixels, (w, h)).expect("encodes");
    std::fs::write(dir.join(format!("{name}.png")), png).expect("written");
}

#[test]
fn the_login_screen_draws_what_the_lock_screen_draws() {
    let dir = std::env::temp_dir().join(format!("sash-like-lock-{}", std::process::id()));
    let uid = login_background::own_uid().unwrap();
    let out = std::env::var_os("SASH_LOOK_OUT").map(PathBuf::from);
    let mut seen: Vec<Vec<u8>> = Vec::new();
    for case in &CASES {
        for scale in [1.0f32, 2.0] {
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let px = (LOGICAL.0 * scale as u32, LOGICAL.1 * scale as u32);
            // The user's session: their settings, their lock screen, what is shared.
            let settings: HashMap<String, String> = case
                .settings
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect();
            let preset = Preset::parse(case.preset).expect("a preset");
            let look = login_look::LoginLook::of(&settings, &preset);
            sash_ui::clock::set_24_hour(look.is_24_hour());
            sash_ui::tree::set_font_size(look.font_size());
            let paper = picture(case, px, scale);
            let lock = lock_views(case, &preset, paper.as_deref(), px, scale);
            login_look::share(&dir, uid, &look.text()).unwrap();
            if let Some(p) = &paper {
                login_background::share_pixels(&dir, uid, p, px).unwrap();
            }
            std::fs::write(dir.join(uid.to_string()).join("keyboard"), "dk\n\n").unwrap();
            // The login screen's process starts with neither.
            sash_ui::clock::set_24_hour(true);
            sash_ui::tree::set_font_size(sash_ui::tree::BASE_FONT_SIZE);
            let login = login_views(&dir, uid, px, scale);
            for ((view, a), b) in ["idle", "password", "message"]
                .iter()
                .zip(&lock)
                .zip(&login)
            {
                let name = format!("{}-{view}-x{scale}", case.name);
                if let Some(out) = &out {
                    save(out, &format!("lock-{name}"), a, px);
                    save(out, &format!("login-{name}"), b, px);
                }
                let off: Vec<(u32, u32)> = a
                    .chunks(4)
                    .zip(b.chunks(4))
                    .enumerate()
                    .filter(|(_, (a, b))| a != b)
                    .map(|(i, _)| (i as u32 % px.0, i as u32 / px.0))
                    .collect();
                assert!(
                    off.is_empty(),
                    "{name}: {} pixels differ, from {:?} to {:?}",
                    off.len(),
                    off.first(),
                    off.last()
                );
            }
            assert!(lock[0] != lock[1] && lock[1] != lock[2], "three views");
            if scale == 1.0 {
                assert!(!seen.contains(&lock[1]), "{}: a case of its own", case.name);
                seen.push(lock[1].clone());
                // Its widgets are really there.
                let bare = Preset {
                    widgets: Vec::new(),
                    placed: None,
                    ..preset.clone()
                };
                if bare != preset {
                    let without = lock_views(case, &bare, paper.as_deref(), px, scale);
                    assert!(without[0] != lock[0], "{}: no widgets", case.name);
                }
            }
        }
    }
    sash_ui::clock::set_24_hour(true);
    sash_ui::tree::set_font_size(sash_ui::tree::BASE_FONT_SIZE);
    let _ = std::fs::remove_dir_all(&dir);
}
