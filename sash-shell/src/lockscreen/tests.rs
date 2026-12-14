// SPDX-License-Identifier: Apache-2.0

//! The lock screen's views, controls and drawing. Made-up names and notifications only.
//! SASH_LOCK_RENDER=<dir> also writes the views as PNG files (looked at before keeping).

use std::{cell::RefCell, rc::Rc, time::Duration};

use sash_text::ClientText;
use sash_ui::{Canvas, IconLoader, Key, Rect, Text, View};

use super::*;

fn loader() -> Rc<RefCell<IconLoader>> {
    Rc::new(RefCell::new(IconLoader::new(
        Vec::new(),
        Vec::new(),
        "",
        false,
    )))
}

fn note(app: &str, count: usize, newest: &str) -> AppNotes {
    AppNotes {
        app: ClientText::from(app),
        icon: None,
        count,
        newest: newest.to_owned(),
    }
}

fn shown() -> Shown {
    Shown {
        date: "Saturday 7 November".into(),
        time: "14:32".into(),
        status: Status {
            layout: Some("EN".into()),
            wifi: Some(true),
            muted: Some(false),
        },
        notes: vec![note("Messages", 2, "14:20"), note("Calendar", 1, "14:05")],
        name: ClientText::from("Alex Doe"),
        initial: "A".into(),
        message: None,
    }
}

fn screen(mode: Mode) -> LockScreen {
    let mut s = LockScreen::new(loader(), shown());
    s.set_mode(mode, Duration::ZERO);
    View::configure(&mut s.ui, (1280, 800));
    s
}

fn names(s: &LockScreen) -> Vec<String> {
    s.ui.semantics()
        .iter()
        .filter(|x| x.focusable)
        .map(|x| match x.name {
            Some(Text::Own(n)) => n.to_string(),
            _ => String::new(),
        })
        .collect()
}

fn labels(s: &LockScreen) -> Vec<String> {
    s.ui.semantics()
        .iter()
        .filter_map(|x| match x.name {
            Some(Text::Own(n)) => Some(n.to_string()),
            _ => None,
        })
        .collect()
}

fn press(s: &mut LockScreen, name: &str) -> Vec<Pressed> {
    let id =
        s.ui.semantics()
            .iter()
            .filter(|x| x.focusable)
            .find(|x| matches!(x.name, Some(Text::Own(n)) if n == name))
            .map(|x| x.id)
            .unwrap_or_else(|| panic!("{name}: {:?}", names(s)));
    s.ui.set_focus(Some(id));
    s.ui.key(Key::Enter, Duration::ZERO);
    s.handle(Duration::ZERO)
}

/// Idle is the mockup: the clock, the cards, the name and the hint, nothing to press.
/// Active adds the field (focused), Unlock and the power buttons, every one named.
#[test]
fn idle_shows_the_clock_and_active_the_password_view() {
    let idle = screen(Mode::Idle);
    assert_eq!(idle.ui.issues(), vec![]);
    assert_eq!(names(&idle), Vec::<String>::new());
    let all = labels(&idle);
    for want in [
        "Saturday 7 November",
        "14:32",
        "Press any key to unlock",
        "2 new notifications",
        "1 new notification",
        "EN",
    ] {
        assert!(all.iter().any(|l| l == want), "{want}: {all:?}");
    }
    let active = screen(Mode::Active);
    assert_eq!(active.ui.issues(), vec![]);
    assert_eq!(
        names(&active),
        ["Password", "Unlock", "Sleep", "Restart", "Power off"]
    );
    assert_eq!(
        active.ui.focused(),
        active.field(),
        "the field takes the keys"
    );
    assert!(
        !labels(&active)
            .iter()
            .any(|l| l == "Press any key to unlock")
    );
}

/// Enter sends what was typed and empties the field; an empty field sends nothing.
#[test]
fn enter_sends_the_password_and_empties_the_field() {
    let mut s = screen(Mode::Active);
    s.ui.key(Key::Enter, Duration::ZERO);
    assert_eq!(s.handle(Duration::ZERO), vec![]);
    s.ui.type_text("hunter2", Duration::ZERO);
    s.ui.key(Key::Enter, Duration::ZERO);
    assert_eq!(
        s.handle(Duration::ZERO),
        vec![Pressed::Unlock("hunter2".into())]
    );
    assert_eq!(s.ui.field_text(s.field().unwrap()), Some(""));
    s.ui.type_text("again", Duration::ZERO);
    assert_eq!(
        press(&mut s, "Unlock"),
        vec![Pressed::Unlock("again".into())]
    );
    // The Debug output never shows it.
    assert_eq!(format!("{:?}", Pressed::Unlock("hunter2".into())), "Unlock");
}

/// While a check runs the field and Unlock are unavailable; the message shows.
#[test]
fn a_check_running_and_its_messages() {
    let mut s = screen(Mode::Active);
    s.update(Shown {
        message: Some(Message::Checking),
        ..shown()
    });
    assert_eq!(names(&s), ["Sleep", "Restart", "Power off"]);
    assert!(labels(&s).iter().any(|l| l == "Checking\u{2026}"));
    s.update(Shown {
        message: Some(Message::Wrong),
        ..shown()
    });
    assert!(names(&s).contains(&"Password".to_owned()));
    assert!(
        labels(&s)
            .iter()
            .any(|l| l == "That password didn\u{2019}t work. Try again.")
    );
}

/// What was typed stays through an update (the clock ticks), and goes when idle.
#[test]
fn typing_survives_updates_but_not_idle() {
    let mut s = screen(Mode::Active);
    s.ui.type_text("abc", Duration::ZERO);
    s.update(Shown {
        time: "14:33".into(),
        ..shown()
    });
    assert_eq!(s.ui.field_text(s.field().unwrap()), Some("abc"));
    s.set_mode(Mode::Idle, Duration::ZERO);
    s.set_mode(Mode::Active, Duration::ZERO);
    assert_eq!(s.ui.field_text(s.field().unwrap()), Some(""));
}

/// Escape empties the field first, then goes idle.
#[test]
fn escape_empties_then_goes_idle() {
    let mut s = screen(Mode::Active);
    s.ui.type_text("abc", Duration::ZERO);
    s.ui.key(Key::Escape, Duration::ZERO);
    assert_eq!(s.handle(Duration::ZERO), vec![]);
    assert_eq!(s.mode(), Mode::Active);
    assert_eq!(s.ui.field_text(s.field().unwrap()), Some(""));
    s.ui.key(Key::Escape, Duration::ZERO);
    assert_eq!(s.handle(Duration::ZERO), vec![]);
    assert_eq!(s.mode(), Mode::Idle);
}

/// Sleep at once; Restart and Power off ask first, Cancel goes back.
#[test]
fn restart_and_power_off_ask_first() {
    let mut s = screen(Mode::Active);
    assert_eq!(press(&mut s, "Sleep"), vec![Pressed::Power(Power::Suspend)]);
    assert_eq!(press(&mut s, "Restart"), vec![]);
    assert_eq!(s.mode(), Mode::Confirm(Power::Restart));
    assert!(
        labels(&s)
            .iter()
            .any(|l| l == "Restart now? Open windows close.")
    );
    assert_eq!(press(&mut s, "Cancel"), vec![]);
    assert_eq!(s.mode(), Mode::Active);
    assert_eq!(press(&mut s, "Power off"), vec![]);
    assert_eq!(s.mode(), Mode::Confirm(Power::PowerOff));
    assert_eq!(
        press(&mut s, "Power off"),
        vec![Pressed::Power(Power::PowerOff)]
    );
    // Escape cancels a confirmation too.
    let mut s = screen(Mode::Active);
    press(&mut s, "Restart");
    s.ui.key(Key::Escape, Duration::ZERO);
    s.handle(Duration::ZERO);
    assert_eq!(s.mode(), Mode::Active);
}

/// At most three cards; none at all leaves no card.
#[test]
fn at_most_three_cards() {
    let mut s = screen(Mode::Idle);
    s.update(Shown {
        notes: (1..=5).map(|i| note("App", i, "14:00")).collect(),
        ..shown()
    });
    let counts = labels(&s)
        .into_iter()
        .filter(|l| l.ends_with("new notifications") || l.ends_with("new notification"))
        .count();
    assert_eq!(counts, MAX_CARDS);
    s.update(Shown {
        notes: Vec::new(),
        ..shown()
    });
    assert!(!labels(&s).iter().any(|l| l.contains("new notification")));
}

/// A made-up wallpaper: soft colour fields, no picture of anything.
fn wallpaper(w: u32, h: u32) -> Vec<u8> {
    let mut out = vec![0u8; (w * h * 4) as usize];
    let blobs = [
        (0.2, 0.3, [214.0, 120.0, 72.0]),
        (0.75, 0.25, [64.0, 132.0, 168.0]),
        (0.55, 0.8, [40.0, 92.0, 84.0]),
    ];
    for y in 0..h {
        for x in 0..w {
            let (fx, fy) = (x as f32 / w as f32, y as f32 / h as f32);
            let mut c = [28.0f32, 34.0, 44.0];
            for (bx, by, col) in blobs {
                let d = ((fx - bx).powi(2) * 2.0 + (fy - by).powi(2)).sqrt();
                let k = (-d * d * 9.0).exp();
                for i in 0..3 {
                    c[i] += (col[i] - c[i]) * k;
                }
            }
            let i = ((y * w + x) * 4) as usize;
            out[i..i + 4].copy_from_slice(&[c[0] as u8, c[1] as u8, c[2] as u8, 255]);
        }
    }
    out
}

fn render(mode: Mode, scale: f32, logical: (u32, u32)) -> (Vec<u8>, u32, u32) {
    let (w, h) = (
        (logical.0 as f32 * scale) as u32,
        (logical.1 as f32 * scale) as u32,
    );
    let mut s = LockScreen::new(loader(), shown());
    s.set_mode(mode, Duration::ZERO);
    s.ui.set_scale(scale);
    View::configure(&mut s.ui, (w, h));
    let paper = wallpaper(w, h);
    let mut pixels = vec![0u8; (w * h * 4) as usize];
    let mut canvas = Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32))
        .expect("canvas")
        .with_scale(scale);
    s.draw(&mut canvas, Wallpaper::Pixels(&paper, (w, h)));
    // A second draw (from the caches) is the same picture.
    let mut again = vec![0u8; pixels.len()];
    let mut canvas = Canvas::new(&mut again, w, h, Rect::new(0, 0, w as i32, h as i32))
        .expect("canvas")
        .with_scale(scale);
    s.draw(&mut canvas, Wallpaper::Pixels(&paper, (w, h)));
    assert!(pixels == again, "cached layers draw the same");
    (pixels, w, h)
}

/// Both views draw at scales 1, 1.5 and 2: the text is light on the wallpaper, the glass
/// lighter than the wallpaper under it (not a blank or a crash).
#[test]
fn both_views_draw_at_every_scale() {
    for scale in [1.0, 1.5, 2.0] {
        for mode in [Mode::Idle, Mode::Active] {
            let (pixels, w, h) = render(mode, scale, (1280, 800));
            assert!(pixels.chunks(4).all(|p| p[3] == 255), "opaque");
            // The time's glyphs: some near-white pixels in the band of the time.
            let band = (h as f32 * 0.17) as u32..(h as f32 * 0.30) as u32;
            let bright = band
                .flat_map(|y| (0..w).map(move |x| (x, y)))
                .filter(|(x, y)| pixels[((y * w + x) * 4) as usize] > 220)
                .count();
            assert!(bright > 500, "{mode:?} x{scale}: {bright}");
            if let Some(dir) = std::env::var_os("SASH_LOCK_RENDER") {
                let name = format!(
                    "lock-{}-x{}.png",
                    if mode == Mode::Idle { "idle" } else { "active" },
                    scale
                );
                let file = std::fs::File::create(std::path::Path::new(&dir).join(name))
                    .expect("render file");
                let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                let mut writer = encoder.write_header().expect("png header");
                writer.write_image_data(&pixels).expect("png data");
            }
        }
    }
}

/// With Animations on, the views change by fading (owner, 2026-12-14): what arrives
/// takes input at once and fades in, rising; what leaves takes none from the start
/// and fades out. The view shown ends 76 from the bottom (the mockup), so the block
/// glides by the difference; only the drawing waits.
#[test]
fn the_views_fade_and_the_block_glides() {
    let ms = Duration::from_millis;
    let mut s = screen(Mode::Idle);
    s.set_animated(true);
    let rect = |s: &LockScreen, id| s.ui.tree().get(id).unwrap().rect();
    let name = s.parts.name.expect("the name");
    let field = s.field().expect("the field");
    let hint = s.parts.hint.expect("the hint");
    let active = s.parts.active.expect("the active view");
    assert_eq!(
        rect(&s, hint).bottom(),
        800 - BOTTOM,
        "idle: the mockup's place"
    );
    let idle_name = rect(&s, name);
    assert!(!s.ui.tree().is_focusable(field), "no field while idle");
    assert_eq!(s.ui.drawn_opacity(field), 0.0);

    s.set_mode(Mode::Active, ms(1000));
    assert_eq!(rect(&s, active).bottom(), 800 - BOTTOM);
    let active_name = rect(&s, name);
    assert!(active_name.y < idle_name.y, "the block makes room");
    assert_eq!(s.ui.drawn_rect(name), Some(idle_name), "drawn where it was");
    assert_eq!(s.ui.focused(), Some(field), "typing goes in at once");
    assert!(names(&s).contains(&"Sleep".to_owned()));
    assert!(s.ui.tree().is_inert(hint), "the hint takes nothing");
    s.ui.advance(ms(1000) + IN / 2);
    let half = s.ui.drawn_opacity(field);
    assert!(half > 0.0 && half < 1.0, "fading in: {half}");
    let drawn = s.ui.drawn_rect(field).unwrap();
    let laid = rect(&s, field);
    assert!(drawn.y > laid.y, "rising: {drawn:?} {laid:?}");
    let mid = s.ui.drawn_rect(name).unwrap().y;
    assert!(mid < idle_name.y && mid > active_name.y, "gliding: {mid}");
    assert!(s.ui.drawn_opacity(hint) < 1.0);
    s.ui.advance(ms(1000) + IN);
    assert!(!s.ui.animating());
    assert_eq!(s.ui.drawn_opacity(field), 1.0);
    assert_eq!(s.ui.drawn_opacity(hint), 0.0);
    assert_eq!(s.ui.drawn_rect(field), Some(laid));
    assert_eq!(s.ui.drawn_rect(name), Some(active_name));

    // Back to idle: the field takes nothing from the start (and is emptied); the
    // block stays while it fades out, then glides down to the mockup's place.
    let frames = |s: &mut LockScreen, from: Duration, to: Duration| {
        let mut t = from;
        while t < to {
            t += ms(16);
            let _ = s.frame_damage(t);
        }
    };
    s.ui.type_text("x", ms(2000));
    s.set_mode(Mode::Idle, ms(2000));
    assert!(!s.ui.tree().is_focusable(field));
    assert!(!names(&s).contains(&"Sleep".to_owned()));
    assert_eq!(s.ui.field_text(field), Some(""));
    assert_eq!(rect(&s, name), active_name, "stays while the field fades");
    frames(&mut s, ms(2000), ms(2000) + OUT / 2);
    let out = s.ui.drawn_opacity(field);
    assert!(out > 0.0 && out < 1.0, "fading out: {out}");
    assert_eq!(rect(&s, field).h, laid.h, "drawn whole while it fades");
    frames(&mut s, ms(2000) + OUT / 2, ms(2000) + OUT + ms(16));
    assert_eq!(rect(&s, name), idle_name, "then the block goes down");
    assert!(s.animating(), "gliding");
    let glide = s.ui.drawn_rect(name).unwrap().y;
    assert!(glide < idle_name.y, "from where it was: {glide}");
    // Interrupted: back to active from where it is drawn, not from a jump.
    let t = ms(2000) + OUT + ms(64);
    frames(&mut s, ms(2000) + OUT + ms(16), t);
    let drawn_then = s.ui.drawn_rect(name).unwrap();
    s.set_mode(Mode::Active, t);
    assert_eq!(s.ui.drawn_rect(name), Some(drawn_then));
    frames(&mut s, t, ms(3000));
    assert!(!s.animating());
    assert_eq!(s.ui.drawn_rect(name), Some(active_name));
    s.set_mode(Mode::Idle, ms(3000));
    frames(&mut s, ms(3000), ms(4000));
    assert!(!s.animating());
    assert_eq!(s.ui.drawn_opacity(field), 0.0);
    assert_eq!(s.ui.drawn_opacity(hint), 1.0);
    assert_eq!(s.ui.drawn_rect(name), Some(idle_name));
}

/// A question takes focus on Cancel: Enter pressed again (or held) never restarts or
/// powers off; the field has the focus back after it.
#[test]
fn a_question_opens_on_cancel() {
    let mut s = screen(Mode::Active);
    assert_eq!(press(&mut s, "Restart"), vec![]);
    assert_eq!(s.mode(), Mode::Confirm(Power::Restart));
    s.ui.key(Key::Enter, Duration::ZERO);
    assert_eq!(s.handle(Duration::ZERO), vec![], "Enter cancels");
    assert_eq!(s.mode(), Mode::Active);
    assert_eq!(s.ui.focused(), s.field());
}

/// Frames of a change of view drawn only inside `frame_damage` are the same as frames
/// drawn whole (nothing of the glass, the shadows or the fading parts is left behind),
/// both ways. SASH_LOCK_RENDER also writes the frames halfway.
#[test]
fn frames_of_a_change_draw_only_what_changed() {
    let ms = Duration::from_millis;
    let (w, h) = (1280u32, 800u32);
    let paper = wallpaper(w, h);
    let mut s = LockScreen::new(loader(), shown());
    s.set_animated(true);
    View::configure(&mut s.ui, (w, h));
    let full = |s: &mut LockScreen| {
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
        s.draw(&mut canvas, Wallpaper::Pixels(&paper, (w, h)));
        pixels
    };
    let _ = full(&mut s);
    for (mode, start, length, name) in [
        (Mode::Active, ms(1000), IN, "lock-waking"),
        (Mode::Idle, ms(2000), OUT, "lock-going-idle"),
    ] {
        s.set_mode(mode, start);
        // A change of view is drawn whole (the shell damages the whole surface).
        let _ = s.frame_damage(start);
        let mut shown_now = full(&mut s);
        let mut t = start;
        while t <= start + OUT + IN + ms(32) {
            t += ms(16);
            for rect in s.frame_damage(t) {
                let clip = rect.intersect(&Rect::new(0, 0, w as i32, h as i32));
                if clip.is_empty() {
                    continue;
                }
                let mut canvas = Canvas::new(&mut shown_now, w, h, clip).expect("canvas");
                s.draw(&mut canvas, Wallpaper::Pixels(&paper, (w, h)));
            }
            let whole = full(&mut s);
            let wrong = shown_now
                .chunks(4)
                .zip(whole.chunks(4))
                .filter(|(a, b)| a != b)
                .count();
            assert_eq!(wrong, 0, "{mode:?} at {:?}: pixels left behind", t - start);
            if t - start >= length / 2
                && t - start < length / 2 + ms(16)
                && let Some(dir) = std::env::var_os("SASH_LOCK_RENDER")
            {
                let file = std::fs::File::create(
                    std::path::Path::new(&dir).join(format!("{name}-x1.png")),
                )
                .expect("render file");
                let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                let mut writer = encoder.write_header().expect("png header");
                writer.write_image_data(&whole).expect("png data");
            }
        }
        assert!(!s.animating(), "{mode:?}: done");
    }
}
