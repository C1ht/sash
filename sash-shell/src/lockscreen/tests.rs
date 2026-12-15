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
        initial: "A".into(),
        message: None,
        // Tuesday 15 December 2026, 12:00 UTC.
        today: Some(sash_ui::clock::Local {
            hour: 12,
            minute: 0,
            second: 0,
            weekday: 2,
            day: 15,
            month: 11,
            year: 2026,
        }),
        epoch: 1_797_336_000,
        // Copenhagen in winter.
        here: 3600,
    }
}

fn screen(mode: Mode) -> LockScreen {
    let mut s = LockScreen::new(loader(), shown());
    s.set_mode(mode, Duration::ZERO);
    s.configure((1280, 800));
    s
}

/// Room for the notification cards and the media card (1280 x 1000).
fn tall(mode: Mode) -> LockScreen {
    let mut s = LockScreen::new(loader(), shown());
    s.set_mode(mode, Duration::ZERO);
    s.configure((1280, 1000));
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
    render_with(mode, scale, logical, None)
}

fn render_with(
    mode: Mode,
    scale: f32,
    logical: (u32, u32),
    media: Option<MediaCard>,
) -> (Vec<u8>, u32, u32) {
    let (w, h) = (
        (logical.0 as f32 * scale) as u32,
        (logical.1 as f32 * scale) as u32,
    );
    let mut s = LockScreen::new(loader(), shown());
    s.set_mode(mode, Duration::ZERO);
    s.set_media(media, Duration::from_secs(84));
    s.ui.set_scale(scale);
    s.configure((w, h));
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

/// Waking and going idle move nothing (owner, 2026-12-15): the password view fades in
/// where the hint was (the hint on the field's line), the block above stays; what
/// arrives takes input at once, what leaves takes none from the start. The view ends 76
/// from the bottom in both. Only the drawing waits.
#[test]
fn the_views_fade_in_place() {
    let ms = Duration::from_millis;
    let mut s = screen(Mode::Idle);
    s.set_animated(true);
    let rect = |s: &LockScreen, id| s.ui.tree().get(id).unwrap().rect();
    let cards = s.parts.cards.expect("the cards");
    let field = s.field().expect("the field");
    let hint = s.parts.hint.expect("the hint");
    let active = s.parts.active.expect("the active view");
    assert_eq!(rect(&s, active).bottom(), 800 - BOTTOM);
    let idle_cards = rect(&s, cards);
    let words = s.parts.shadowed.iter().copied().find(|&n| {
        s.ui.tree().get(n).and_then(|n| n.label_text()).is_some_and(
            |(t, _)| matches!(t, Text::Own(o) if o.as_ref() == "Press any key to unlock"),
        )
    });
    let words = rect(&s, words.expect("the hint's text"));
    let laid = rect(&s, field);
    let centre = |r: Rect| r.y * 2 + r.h;
    assert!(
        (centre(words) - centre(laid)).abs() <= 2,
        "the hint on the field's line: {words:?} {laid:?}"
    );
    assert!(!s.ui.tree().is_focusable(field), "no field while idle");
    assert_eq!(s.ui.drawn_opacity(field), 0.0);

    s.set_mode(Mode::Active, ms(1000));
    assert_eq!(rect(&s, cards), idle_cards, "the block stays");
    assert_eq!(rect(&s, field), laid);
    assert_eq!(s.ui.focused(), Some(field), "typing goes in at once");
    assert!(names(&s).contains(&"Sleep".to_owned()));
    assert!(s.ui.tree().is_inert(hint), "the hint takes nothing");
    s.ui.advance(ms(1000) + IN / 2);
    let half = s.ui.drawn_opacity(field);
    assert!(half > 0.0 && half < 1.0, "fading in: {half}");
    assert_eq!(s.ui.drawn_rect(field), Some(laid), "in place, no rise");
    assert_eq!(s.ui.drawn_rect(cards), Some(idle_cards), "nothing glides");
    assert!(s.ui.drawn_opacity(hint) < 1.0);
    s.ui.advance(ms(1000) + IN);
    assert!(!s.ui.animating());
    assert_eq!(s.ui.drawn_opacity(field), 1.0);
    assert_eq!(s.ui.drawn_opacity(hint), 0.0);

    // Back to idle: the field takes nothing from the start (and is emptied); nothing
    // moves while it fades out or after.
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
    frames(&mut s, ms(2000), ms(2000) + OUT / 2);
    let out = s.ui.drawn_opacity(field);
    assert!(out > 0.0 && out < 1.0, "fading out: {out}");
    assert_eq!(rect(&s, field).h, laid.h, "drawn whole while it fades");
    // Interrupted: back to active from the drawn opacity.
    let t = ms(2000) + OUT / 2;
    s.set_mode(Mode::Active, t);
    frames(&mut s, t, ms(3000));
    assert!(!s.animating());
    s.set_mode(Mode::Idle, ms(3000));
    frames(&mut s, ms(3000), ms(4000));
    assert!(!s.animating());
    assert_eq!(s.ui.drawn_opacity(field), 0.0);
    assert_eq!(s.ui.drawn_opacity(hint), 1.0);
    assert_eq!(rect(&s, cards), idle_cards);
    assert_eq!(s.ui.drawn_rect(cards), Some(idle_cards));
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

/// A made-up cover: a teal-to-gold field with a pale disc (no picture of anything).
fn art() -> Arc<Art> {
    let side = crate::system::media::ART_KEPT;
    let mut rgba = Vec::with_capacity((side * side * 4) as usize);
    for y in 0..side {
        for x in 0..side {
            let t = (x + y) as f32 / (2 * side) as f32;
            let (dx, dy) = (x as f32 - side as f32 * 0.6, y as f32 - side as f32 * 0.3);
            let disc = (dx * dx + dy * dy).sqrt() < side as f32 * 0.17;
            let c = if disc {
                [194.0, 169.0, 75.0]
            } else {
                [27.0 + 30.0 * t, 74.0 + 40.0 * t, 87.0 - 10.0 * t]
            };
            rgba.extend_from_slice(&[c[0] as u8, c[1] as u8, c[2] as u8, 255]);
        }
    }
    Arc::new(Art { rgba, side })
}

fn media(playing: bool) -> MediaCard {
    MediaCard {
        key: 1,
        title: ClientText::from("Night Route"),
        artist: ClientText::from("Halden Quartet"),
        player: ClientText::from("Player"),
        icon: None,
        art: Some(art()),
        length: Some(Duration::from_secs(222)),
        playing,
        can_previous: true,
        can_next: true,
        can_play_pause: true,
    }
}

fn node_named(s: &LockScreen, name: &str) -> NodeId {
    s.ui.semantics()
        .iter()
        .find(|x| matches!(x.name, Some(Text::Own(n)) if n == name))
        .map(|x| x.id)
        .unwrap_or_else(|| panic!("{name}"))
}

fn rect_of(s: &LockScreen, id: NodeId) -> Rect {
    s.ui.tree().get(id).unwrap().rect()
}

/// The card sits 8 under the notification cards, 377 wide, the avatar 55 under it; its
/// buttons are one tab stop (named), play/pause 44 between two 34s, centred.
#[test]
fn the_media_card_sits_under_the_cards() {
    let mut s = tall(Mode::Active);
    let avatar_before = rect_of(&s, s.parts.slot.unwrap());
    let redraw = s.set_media(Some(media(true)), Duration::from_secs(84));
    assert_eq!(redraw, Redraw::All, "the block grew");
    assert_eq!(s.ui.issues(), vec![]);
    let card = rect_of(&s, s.parts.card.unwrap());
    assert_eq!(card.w, widget_width(2));
    assert_eq!(
        card.h,
        13 + 55 + 13 + 17 + 6 + 44 + 8,
        "the mockup's height"
    );
    let cards = rect_of(&s, s.parts.cards.unwrap());
    assert_eq!(card.y - (cards.y + cards.h), CARDS_APART);
    let avatar = rect_of(&s, s.parts.slot.unwrap());
    assert_eq!(avatar.y - (card.y + card.h), CARDS_TO_VIEW);
    // The block keeps its bottom: everything above the avatar moved up.
    assert_eq!(
        avatar.y, avatar_before.y,
        "the view still ends 76 from the bottom"
    );
    let [prev, play, next] = ["Previous", "Pause", "Next"].map(|n| rect_of(&s, node_named(&s, n)));
    assert_eq!((prev.w, play.w, next.w), (34, 44, 34));
    assert_eq!(play.x - (prev.x + prev.w), CONTROLS_GAP);
    let centre = card.x + card.w / 2;
    assert!((play.x + play.w / 2 - centre).abs() <= 1, "centred");
    let art = rect_of(&s, s.parts.art.unwrap());
    assert_eq!((art.x - card.x, art.y - card.y, art.w), (13, 13, 55));
    // One tab stop for the three (arrows inside), after the password view's.
    let stops = names(&s);
    assert!(stops.iter().any(|n| n == "Previous"), "{stops:?}");
    // Gone: the block as it was.
    assert_eq!(s.set_media(None, Duration::ZERO), Redraw::All);
    assert_eq!(rect_of(&s, s.parts.slot.unwrap()), avatar_before);
    assert!(!labels(&s).iter().any(|l| l == "Previous"));
}

/// No notification cards: the media card alone, 55 above the avatar.
#[test]
fn the_media_card_alone() {
    let mut s = LockScreen::new(
        loader(),
        Shown {
            notes: Vec::new(),
            ..shown()
        },
    );
    s.set_media(Some(media(true)), Duration::ZERO);
    s.configure((1280, 1000));
    let card = rect_of(&s, s.parts.card.unwrap());
    let cards = rect_of(&s, s.parts.cards.unwrap());
    assert_eq!(card.y, cards.y + cards.h, "no space above it");
    let avatar = rect_of(&s, s.parts.slot.unwrap());
    assert_eq!(avatar.y - (card.y + card.h), CARDS_TO_VIEW);
}

/// The buttons ask; play becomes pause in place (the same node, the focus kept); what
/// the player cannot do is unavailable.
#[test]
fn the_buttons_ask_and_change_in_place() {
    let mut s = tall(Mode::Active);
    let card = media(true);
    s.set_media(Some(card.clone()), Duration::from_secs(84));
    assert_eq!(
        press(&mut s, "Pause"),
        vec![Pressed::Media(MediaCall::PlayPause)]
    );
    assert_eq!(press(&mut s, "Next"), vec![Pressed::Media(MediaCall::Next)]);
    assert_eq!(
        press(&mut s, "Previous"),
        vec![Pressed::Media(MediaCall::Previous)]
    );
    let play = node_named(&s, "Pause");
    s.ui.set_focus(Some(play));
    let paused = MediaCard {
        playing: false,
        ..card.clone()
    };
    let redraw = s.set_media(Some(paused.clone()), Duration::from_secs(84));
    assert!(matches!(redraw, Redraw::Rects(_)), "only the card");
    assert_eq!(node_named(&s, "Play"), play, "the same button");
    assert_eq!(s.ui.focused(), Some(play), "the focus stays");
    let mut cannot = paused.clone();
    cannot.can_next = false;
    s.set_media(Some(cannot), Duration::from_secs(84));
    assert!(!names(&s).iter().any(|n| n == "Next"), "unavailable");
    // Another track: rebuilt, the focus on the same button of the new card.
    let mut other = paused.clone();
    other.title = ClientText::from("Harbour Lights");
    let redraw = s.set_media(Some(other), Duration::ZERO);
    assert!(
        matches!(redraw, Redraw::Rects(_)),
        "the same size in the same place"
    );
    assert_eq!(
        s.ui.focused(),
        Some(node_named(&s, "Play")),
        "the new card's play"
    );
}

/// The time moves only the progress row, once per shown second; no length, no bar.
#[test]
fn the_time_moves_only_the_progress_row() {
    let mut s = tall(Mode::Idle);
    let card = media(true);
    s.set_media(Some(card.clone()), Duration::from_secs(84));
    assert!(labels(&s).iter().any(|l| l == "1:24"));
    assert!(labels(&s).iter().any(|l| l == "3:42"));
    let Redraw::Rects(rects) = s.set_elapsed(Duration::from_millis(85_000)) else {
        panic!("a new second draws");
    };
    let row = rect_of(&s, s.parts.bar.unwrap());
    for r in &rects {
        assert!(r.h <= 19 && (r.y - row.y).abs() <= 8, "the row only: {r:?}");
    }
    assert!(labels(&s).iter().any(|l| l == "1:25"));
    assert_eq!(
        s.set_elapsed(Duration::from_millis(85_010)),
        Redraw::Nothing,
        "the same second, the same bar"
    );
    // Past the end: held at the length.
    s.set_elapsed(Duration::from_secs(900));
    assert!(labels(&s).iter().filter(|l| *l == "3:42").count() == 2);
    // No length: no time, no bar; an hour-long one shows hours.
    let mut live = card.clone();
    live.length = None;
    s.set_media(Some(live), Duration::from_secs(5));
    assert!(s.parts.bar.is_none());
    assert!(
        !labels(&s)
            .iter()
            .any(|l| l.contains(':') && l != "14:32" && !l.starts_with("14:"))
    );
    assert_eq!(clock_time(Duration::from_secs(3723)), "1:02:03");
}

/// The card draws at every scale in both views: the art (cut to its radius, its shadow
/// under it) and the bar; with no art the player's icon on its plate. The views also go
/// to SASH_LOCK_RENDER (looked at before keeping).
#[test]
fn the_media_card_draws_at_every_scale() {
    for scale in [1.0, 1.5, 2.0] {
        for mode in [Mode::Idle, Mode::Active] {
            let (pixels, w, h) = render_with(mode, scale, (1280, 800), Some(media(true)));
            assert!(pixels.chunks(4).all(|p| p[3] == 255), "opaque");
            // The art's gold disc shows somewhere.
            let gold = pixels
                .chunks(4)
                .filter(|p| p[0] > 170 && p[1] > 150 && p[2] < 110 && p[0] > p[2] + 60)
                .count();
            assert!(
                gold > (40.0 * scale * scale) as usize,
                "{mode:?} x{scale}: {gold}"
            );
            if let Some(dir) = std::env::var_os("SASH_LOCK_RENDER") {
                let name = format!(
                    "lock-media-{}-x{}.png",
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
    let mut bare = media(false);
    bare.art = None;
    let (pixels, _, _) = render_with(Mode::Idle, 1.0, (1280, 800), Some(bare));
    assert!(pixels.chunks(4).all(|p| p[3] == 255));
}

/// A short screen: the notification cards go first (the oldest app's first), then the
/// media card; the password view always fits, also measured while idle.
#[test]
fn a_short_screen_drops_cards_before_the_password_view() {
    let three = Shown {
        notes: vec![
            note("Messages", 2, "14:20"),
            note("Calendar", 1, "14:05"),
            note("Mail", 4, "13:50"),
        ],
        ..shown()
    };
    let mut dropped_media_at = None;
    for height in (560..=1200).rev().step_by(20) {
        for mode in [Mode::Idle, Mode::Active] {
            let mut s = LockScreen::new(loader(), three.clone());
            s.set_mode(mode, Duration::ZERO);
            s.configure((1280, height));
            s.set_media(Some(media(true)), Duration::ZERO);
            let shown_cards: Vec<String> = labels(&s)
                .into_iter()
                .filter(|l| l.contains("new notification"))
                .collect();
            let card = s.parts.card.is_some();
            if height == 1200 {
                assert_eq!((shown_cards.len(), card), (3, true), "room for all");
            }
            // The media card goes only after every notification card.
            if !card {
                assert!(shown_cards.is_empty(), "{height}: cards before media");
                dropped_media_at.get_or_insert(height);
            }
            if !shown_cards.is_empty() {
                assert_eq!(shown_cards[0], "2 new notifications", "the newest app kept");
            }
            // The password view inside the screen, above the power band.
            s.set_mode(Mode::Active, Duration::ZERO);
            s.configure((1280, height));
            let field = rect_of(&s, s.field().unwrap());
            assert!(
                field.y + field.h <= height as i32 - BOTTOM,
                "{height}: {field:?}"
            );
        }
    }
    assert!(
        dropped_media_at.is_some(),
        "a short enough screen drops the media card"
    );
}

/// A click on the media card is the card's (play works in the idle view); elsewhere it
/// is not.
#[test]
fn the_media_card_takes_its_own_clicks() {
    let mut s = tall(Mode::Idle);
    s.set_media(Some(media(true)), Duration::ZERO);
    let play = rect_of(&s, node_named(&s, "Pause"));
    let card = rect_of(&s, s.parts.card.unwrap());
    let (x, y) = (
        f64::from(play.x + play.w / 2),
        f64::from(play.y + play.h / 2),
    );
    assert!(s.on_widget(x, y));
    assert!(
        s.on_widget(f64::from(card.x + 2), f64::from(card.y + 2)),
        "the card's edge"
    );
    assert!(
        !s.on_widget(f64::from(card.x - 5), f64::from(card.y)),
        "beside it"
    );
    assert!(!s.on_widget(640.0, 200.0), "the clock");
    View::input(
        &mut s.ui,
        sash_ui::Input::Pointer(sash_ui::Pointer::Press { x, y }),
        Duration::ZERO,
    );
    View::input(
        &mut s.ui,
        sash_ui::Input::Pointer(sash_ui::Pointer::Release { x, y }),
        Duration::ZERO,
    );
    assert_eq!(
        s.handle(Duration::ZERO),
        vec![Pressed::Media(MediaCall::PlayPause)]
    );
    assert_eq!(s.mode(), Mode::Idle, "still idle");
    s.set_media(None, Duration::ZERO);
    assert!(!s.on_widget(x, y), "no card, no widget");
}

/// Timing (run by hand, release): the first and a second full draw of the lock screen
/// at 5120 x 1440, the first picture's cost before sash-wm can drop it in.
#[test]
#[ignore]
fn first_picture_time_at_5120x1440() {
    let (w, h) = (5120u32, 1440u32);
    let paper = wallpaper(w, h);
    use crate::lock_presets::Kind;
    let full = vec![widget(Kind::Calendar, 3, 0), widget(Kind::WorldClock, 3, 3)];
    for (round, row) in [
        (0, None),
        (1, None),
        (2, None),
        (0, Some(&full)),
        (1, Some(&full)),
    ] {
        let t0 = std::time::Instant::now();
        let mut s = LockScreen::new(loader(), shown());
        if let Some(row) = row {
            s.set_widgets(row.clone());
        }
        s.set_mode(Mode::Idle, Duration::ZERO);
        s.configure((w, h));
        let made = t0.elapsed();
        // Rounds after the first get the glass made in advance, as the shell does.
        if round > 0 {
            s.set_glass(std::sync::Arc::new(Glass::prepare(&paper, (w, h), 1.0)));
        }
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
        let t1 = std::time::Instant::now();
        s.draw(&mut canvas, Wallpaper::Pixels(&paper, (w, h)));
        let first = t1.elapsed();
        let t2 = std::time::Instant::now();
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
        s.draw(&mut canvas, Wallpaper::Pixels(&paper, (w, h)));
        let second = t2.elapsed();
        let what = if row.is_some() { "full row" } else { "music" };
        eprintln!(
            "{what}, round {round}: made {made:?}, first draw {first:?}, second draw {second:?}"
        );
    }
}

/// Timing (run by hand): the glass's blurred wallpaper alone at 5120 x 1440.
#[test]
#[ignore]
fn blurred_wallpaper_time_at_5120x1440() {
    let (w, h) = (5120u32, 1440u32);
    let paper = wallpaper(w, h);
    for _ in 0..3 {
        let t = std::time::Instant::now();
        let _ = blurred_wallpaper(&paper, (w, h), GLASS_BLUR);
        eprintln!("blurred wallpaper {:?}", t.elapsed());
    }
}

/// The glass made in advance (the shell's worker) draws exactly what the lock screen
/// would have made itself; a glass for another size is not used.
#[test]
fn glass_made_in_advance_draws_the_same() {
    let (w, h) = (1280u32, 800u32);
    let paper = wallpaper(w, h);
    let draw = |glass: Option<Glass>| {
        let mut s = LockScreen::new(loader(), shown());
        s.set_mode(Mode::Active, Duration::ZERO);
        s.configure((w, h));
        if let Some(g) = glass {
            s.set_glass(std::sync::Arc::new(g));
        }
        let ready = s.glass_ready((w, h), 1.0);
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas =
            Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32)).expect("canvas");
        s.draw(&mut canvas, Wallpaper::Pixels(&paper, (w, h)));
        (ready, pixels)
    };
    let (ready_none, own) = draw(None);
    assert!(!ready_none);
    let (ready, given) = draw(Some(Glass::prepare(&paper, (w, h), 1.0)));
    assert!(ready, "used before the first draw");
    assert!(own == given, "the same picture");
    // Made for another size: not used, made again at the right one.
    let (ready_other, other) = draw(Some(Glass::prepare(&wallpaper(640, 400), (640, 400), 1.0)));
    assert!(!ready_other);
    assert!(own == other);
}

fn music(size: u8, cell: u8) -> crate::lock_presets::Widget {
    crate::lock_presets::Widget {
        kind: crate::lock_presets::Kind::Music,
        size,
        cell,
    }
}

/// The avatar sits in the bottom left corner, level with the power buttons, and no
/// account name is shown (owner, 2026-12-15).
#[test]
fn the_avatar_sits_bottom_left_and_no_name_shows() {
    let s = screen(Mode::Active);
    let avatar = rect_of(&s, s.parts.avatar.unwrap());
    assert_eq!(avatar.x, STATUS_RIGHT);
    let sleep = rect_of(&s, node_named(&s, "Sleep"));
    let centre = |r: Rect| 2 * r.y + r.h;
    assert!(
        (centre(avatar) - centre(sleep)).abs() <= 1,
        "level with the power buttons"
    );
    assert!(avatar.y + avatar.h <= 800);
    let all: Vec<String> =
        s.ui.semantics()
            .iter()
            .filter_map(|x| x.name.as_ref().map(|n| format!("{n:?}")))
            .collect();
    assert!(!all.iter().any(|n| n.contains("Alex")), "{all:?}");
}

/// The row: widgets in their cells (182 each, 13 apart), centred on the cells in use;
/// an empty cell between two keeps its place.
#[test]
fn widgets_take_their_cells() {
    for (size, width) in [(1, 182), (2, 377), (3, 572)] {
        let mut s = tall(Mode::Idle);
        s.set_widgets(vec![music(size, 0)]);
        s.set_media(Some(media(true)), Duration::ZERO);
        assert_eq!(s.ui.issues(), vec![]);
        let card = rect_of(&s, s.parts.card.unwrap());
        assert_eq!((card.w, card.h), (width, WIDGET_HEIGHT), "{size} x 1");
        assert!(((card.x + card.w / 2) - 640).abs() <= 1, "centred");
        assert!(node_named(&s, "Next") != node_named(&s, "Previous"));
    }
    // 1 x 1: the buttons inside the cell, a click there works the card.
    let mut s = tall(Mode::Idle);
    s.set_widgets(vec![music(1, 4)]);
    s.set_media(Some(media(true)), Duration::ZERO);
    let card = rect_of(&s, s.parts.card.unwrap());
    for n in ["Previous", "Pause", "Next"] {
        let b = rect_of(&s, node_named(&s, n));
        assert!(b.x >= card.x && b.x + b.w <= card.x + card.w, "{n} inside");
    }
    assert!(s.on_widget(f64::from(card.x + 5), f64::from(card.y + 5)));
}

/// A preset without the music widget shows no card and no gap while music plays.
#[test]
fn no_music_widget_no_card() {
    let mut s = tall(Mode::Idle);
    let slot_before = rect_of(&s, s.parts.slot.unwrap());
    s.set_widgets(Vec::new());
    s.set_media(Some(media(true)), Duration::ZERO);
    assert!(s.parts.card.is_none());
    assert_eq!(
        rect_of(&s, s.parts.slot.unwrap()),
        slot_before,
        "nothing moved"
    );
    let mut s = LockScreen::new(
        loader(),
        Shown {
            notes: Vec::new(),
            ..shown()
        },
    );
    s.set_widgets(Vec::new());
    s.set_media(Some(media(true)), Duration::ZERO);
    s.configure((1280, 1000));
    let gap = rect_of(&s, s.parts.gap.unwrap());
    assert_eq!(gap.h, 0, "no gap above the view");
}

/// A screen narrower than the row: widgets go from the right until it fits inside the
/// side margins (34 each); the first always shows.
#[test]
fn a_narrow_screen_keeps_what_fits() {
    let mut s = LockScreen::new(loader(), shown());
    s.set_widgets(vec![music(3, 3)]);
    s.set_media(Some(media(true)), Duration::ZERO);
    s.configure((600, 1000));
    let card = rect_of(&s, s.parts.card.unwrap());
    assert_eq!(card.w, 572, "one widget always shows");
    s.configure((500, 1000));
    assert!(s.parts.card.is_some());
    // The rule with several widgets (the kinds of K2 and later): from the right.
    let row = vec![music(1, 0), music(2, 2), music(1, 5)];
    let cells = |room| {
        fit_row(row.clone(), room)
            .iter()
            .map(|w| w.cell)
            .collect::<Vec<_>>()
    };
    assert_eq!(cells(1157), [0, 2, 5], "all six cells");
    assert_eq!(cells(1156), [0, 2]);
    assert_eq!(cells(767), [0, 2], "four cells");
    assert_eq!(cells(766), [0]);
    assert_eq!(cells(100), [0], "the first stays");
    assert_eq!(cells(0), [0, 2, 5], "unknown width: all");
}

/// How long a Settings preview takes (ignored: a measurement): the list's 182 x 89 and
/// the editor's 779 x 233, with the stand-in wallpaper.
#[test]
#[ignore]
fn preview_time() {
    use crate::lock_presets::Kind;
    for (size, full) in [
        ((182u32, 89u32), false),
        ((779, 233), false),
        ((182, 89), true),
        ((779, 233), true),
    ] {
        let mut times = Vec::new();
        for _ in 0..11 {
            let t = std::time::Instant::now();
            let logical = (720 * size.0 / size.1, 720);
            let mut preset = crate::lock_presets::Preset::empty();
            if full {
                preset.widgets = vec![widget(Kind::Calendar, 3, 0), widget(Kind::WorldClock, 3, 3)];
            } else {
                preset.widgets.push(music(2, 2));
            }
            let px = preview(
                loader(),
                &preset,
                size == (779, 233),
                {
                    let (a, b) =
                        crate::wallpaper::stand_in(sash_theme::Theme::of(sash_theme::Mode::Dark));
                    Wallpaper::StandIn(a, b)
                },
                size,
                logical,
                ("14:32".into(), "Saturday 7 November".into()),
            );
            times.push(t.elapsed());
            assert_eq!(px.len() as u32, size.0 * size.1 * 4);
            if let (Some(dir), true) = (std::env::var_os("SASH_LOCK_RENDER"), full) {
                let name = format!("lock-preview-full-{}.png", size.0);
                let file = std::fs::File::create(std::path::Path::new(&dir).join(name))
                    .expect("render file");
                let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), size.0, size.1);
                encoder.set_color(png::ColorType::Rgba);
                encoder.set_depth(png::BitDepth::Eight);
                let mut writer = encoder.write_header().expect("png header");
                writer.write_image_data(&px).expect("png data");
            }
        }
        times.sort();
        eprintln!(
            "preview {size:?}{}: median {:?}, max {:?}",
            if full { ", full row" } else { "" },
            times[5],
            times[10]
        );
    }
}

fn widget(kind: crate::lock_presets::Kind, size: u8, cell: u8) -> crate::lock_presets::Widget {
    crate::lock_presets::Widget { kind, size, cell }
}

/// The calendar and the world clock fill the row (6 cells at 1280 wide): today's
/// weekday, day and month, this month and the next; London, New York and Tokyo at
/// 12:00 UTC on 15 December 2026.
#[test]
fn the_calendar_and_the_world_clock() {
    use crate::lock_presets::Kind;
    let mut s = tall(Mode::Idle);
    s.set_widgets(vec![
        widget(Kind::Calendar, 3, 0),
        widget(Kind::WorldClock, 3, 3),
    ]);
    assert_eq!(s.ui.issues(), vec![]);
    let all = labels(&s);
    for want in ["Tuesday", "15", "December", "January", "31"] {
        assert!(all.iter().any(|l| l == want), "{want} in {all:?}");
    }
    let calendar = rect_of(&s, node_named(&s, "Calendar"));
    let clock = rect_of(&s, node_named(&s, "World clock"));
    assert_eq!((calendar.w, calendar.h), (572, WIDGET_HEIGHT));
    assert_eq!(clock.x - (calendar.x + calendar.w), CELL_GAP);
    if !std::path::Path::new("/usr/share/zoneinfo/Asia/Tokyo").exists() {
        println!("  skipped: tzdata not installed");
        return;
    }
    for (city, time) in [
        ("London", "12:00"),
        ("New York", "07:00"),
        ("Tokyo", "21:00"),
    ] {
        assert!(all.iter().any(|l| l == city), "{city} in {all:?}");
        assert!(all.iter().any(|l| l == time), "{time} in {all:?}");
    }
    for note in ["Today, -1 h", "Today, -6 h", "Today, +8 h"] {
        assert!(all.iter().any(|l| l == note), "{note} in {all:?}");
    }
}

/// A minute later the clocks change in place (the same labels, the focus kept); a new
/// day builds the calendar again.
#[test]
fn the_clocks_tick_and_the_calendar_turns() {
    use crate::lock_presets::Kind;
    if !std::path::Path::new("/usr/share/zoneinfo/Europe/London").exists() {
        println!("  skipped: tzdata not installed");
        return;
    }
    let mut s = tall(Mode::Idle);
    s.set_widgets(vec![
        widget(Kind::Calendar, 1, 0),
        widget(Kind::WorldClock, 1, 1),
    ]);
    let city = s.clock_parts[0].0;
    let text = |s: &LockScreen, id| {
        s.ui.tree()
            .get(id)
            .and_then(|n| n.label_text().map(|(t, _)| t.clone()))
            .and_then(|t| match t {
                Text::Own(t) => Some(t.to_string()),
                _ => None,
            })
    };
    assert_eq!(text(&s, city).as_deref(), Some("12:00"));
    let mut later = shown();
    later.epoch += 60;
    later.today.as_mut().unwrap().minute = 1;
    s.update(later.clone());
    assert_eq!(s.clock_parts[0].0, city, "the same label");
    assert_eq!(text(&s, city).as_deref(), Some("12:01"));
    let mut tomorrow = later;
    tomorrow.epoch += 86400;
    let t = tomorrow.today.as_mut().unwrap();
    (t.day, t.weekday) = (16, 3);
    s.update(tomorrow);
    let all = labels(&s);
    assert!(all.iter().any(|l| l == "Wednesday") && all.iter().any(|l| l == "16"));
    assert_eq!(s.ui.issues(), vec![]);
}

/// Every month of a year fits the 3 x 1 calendar (six-week months included), at
/// every scale; drawn opaque. SASH_LOCK_RENDER=<dir> writes a picture to look at.
#[test]
fn every_month_fits() {
    use crate::lock_presets::Kind;
    for month in 0..12 {
        let mut sh = shown();
        let t = sh.today.as_mut().unwrap();
        (t.month, t.day) = (month, 1);
        t.weekday = sash_ui::clock::weekday(2026, month, 1);
        let mut s = LockScreen::new(loader(), sh);
        s.configure((1280, 1000));
        s.set_widgets(vec![
            widget(Kind::Calendar, 3, 0),
            widget(Kind::WorldClock, 3, 3),
        ]);
        assert_eq!(s.ui.issues(), vec![], "month {month}");
    }
    for scale in [1.0, 1.5, 2.0] {
        let (w, h) = ((1280.0 * scale) as u32, (1000.0 * scale) as u32);
        let mut s = LockScreen::new(loader(), shown());
        s.set_widgets(vec![
            widget(Kind::Calendar, 3, 0),
            widget(Kind::WorldClock, 3, 3),
        ]);
        s.ui.set_scale(scale);
        s.configure((w, h));
        let paper = wallpaper(w, h);
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let mut canvas = Canvas::new(&mut pixels, w, h, Rect::new(0, 0, w as i32, h as i32))
            .expect("canvas")
            .with_scale(scale);
        s.draw(&mut canvas, Wallpaper::Pixels(&paper, (w, h)));
        assert!(pixels.chunks(4).all(|p| p[3] == 255));
        if let Some(dir) = std::env::var_os("SASH_LOCK_RENDER") {
            let name = format!("lock-calendar-clock-x{scale}.png");
            let file =
                std::fs::File::create(std::path::Path::new(&dir).join(name)).expect("render file");
            let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
            encoder.set_color(png::ColorType::Rgba);
            encoder.set_depth(png::BitDepth::Eight);
            let mut writer = encoder.write_header().expect("png header");
            writer.write_image_data(&pixels).expect("png data");
        }
    }
}

/// A preset's own cities, in its order; the widest note fits a 1 x 1 cell (Chatham seen
/// from Hawaii: "Tomorrow, +23 h 45 min").
#[test]
fn a_presets_own_cities() {
    use crate::lock_presets::Kind;
    if !std::path::Path::new("/usr/share/zoneinfo/Pacific/Chatham").exists() {
        println!("  skipped: tzdata not installed");
        return;
    }
    let mut s = tall(Mode::Idle);
    s.set_cities(vec!["Asia/Kolkata".into(), "Pacific/Chatham".into()]);
    s.set_widgets(vec![widget(Kind::WorldClock, 3, 0)]);
    assert_eq!(s.ui.issues(), vec![]);
    let all = labels(&s);
    for want in [
        "Kolkata",
        "17:30",
        "Today, +4 h 30 min",
        "Chatham",
        "Tomorrow, +12 h 45 min",
    ] {
        assert!(all.iter().any(|l| l == want), "{want} in {all:?}");
    }
    assert!(!all.iter().any(|l| l == "London"), "only its own cities");
    // 02:00 on the 15th in Hawaii is 01:45 on the 16th in Chatham.
    let far = Shown {
        here: -36000,
        ..shown()
    };
    let mut s = LockScreen::new(loader(), far);
    s.configure((1280, 1000));
    s.set_cities(vec!["Pacific/Chatham".into()]);
    s.set_widgets(vec![widget(Kind::WorldClock, 1, 0)]);
    assert_eq!(s.ui.issues(), vec![]);
    let note = s.clock_parts[0].1;
    let card = rect_of(&s, node_named(&s, "World clock"));
    let r = rect_of(&s, note);
    assert!(r.x + r.w <= card.x + card.w, "{r:?} inside {card:?}");
    assert!(
        labels(&s).iter().any(|l| l == "Tomorrow, +23 h 45 min"),
        "{:?}",
        labels(&s)
    );
}

/// The calendar and the clock always show (unlike music), so short screens are checked
/// with them: three notification cards, 1280 x 800 and 1366 x 768, both views; the
/// password view fits, the cards go before the row. Neither card takes a click or the
/// focus (only music works while locked).
#[test]
fn the_row_on_short_screens() {
    use crate::lock_presets::Kind;
    let three = Shown {
        notes: vec![
            note("Messages", 2, "14:20"),
            note("Calendar", 1, "14:05"),
            note("Mail", 4, "13:50"),
        ],
        ..shown()
    };
    let row = vec![widget(Kind::Calendar, 3, 0), widget(Kind::WorldClock, 3, 3)];
    for size in [(1280, 800), (1366, 768), (1280, 600)] {
        for mode in [Mode::Idle, Mode::Active] {
            let mut s = LockScreen::new(loader(), three.clone());
            s.set_widgets(row.clone());
            s.set_mode(mode, Duration::ZERO);
            s.configure(size);
            assert_eq!(s.ui.issues(), vec![], "{size:?} {mode:?}");
            let cards = labels(&s)
                .into_iter()
                .filter(|l| l.contains("new notification"))
                .count();
            let has_row = s.ui.semantics().iter().any(|x| {
                matches!(&x.name, Some(Text::Own(n)) if n.as_ref() == "Calendar") && x.rect.w > 0
            });
            if !has_row {
                assert_eq!(cards, 0, "{size:?}: the cards go first");
            }
            s.set_mode(Mode::Active, Duration::ZERO);
            s.configure(size);
            let field = rect_of(&s, s.field().unwrap());
            assert!(
                field.y + field.h <= size.1 as i32 - BOTTOM,
                "{size:?}: {field:?}"
            );
        }
    }
    let mut s = tall(Mode::Idle);
    s.set_widgets(row);
    let calendar = rect_of(&s, node_named(&s, "Calendar"));
    let clock = rect_of(&s, node_named(&s, "World clock"));
    for r in [calendar, clock] {
        assert!(!s.on_widget(f64::from(r.x + 20), f64::from(r.y + 20)));
    }
    assert!(
        !names(&s)
            .iter()
            .any(|n| n == "Calendar" || n == "World clock"),
        "not focusable"
    );
}
