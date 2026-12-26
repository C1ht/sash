// SPDX-License-Identifier: Apache-2.0

//! The notification model: parsing and caps, and the banners with fake time.

use std::{collections::HashMap, time::Duration};

use zbus::zvariant::{OwnedValue, Value};

use super::*;

fn request(summary: &str) -> Request {
    Request {
        app_name: "Mail".into(),
        app_icon: String::new(),
        summary: summary.into(),
        body: "Alex Doe: lunch?".into(),
        actions: Vec::new(),
        hints: HashMap::new(),
        expire_timeout: -1,
    }
}

fn value(v: Value<'_>) -> OwnedValue {
    OwnedValue::try_from(v).expect("a plain value")
}

/// A note from its own app ("App <id>"): notes from one app would pile.
fn note(id: u32) -> Note {
    let mut r = request("Hello");
    r.app_name = format!("App {id}");
    Note::new(id, r, 0)
}

fn secs(s: u64) -> Duration {
    Duration::from_secs(s)
}

#[test]
fn a_request_becomes_a_capped_note() {
    let mut r = request("Hi");
    r.summary = "x".repeat(5000);
    r.actions = [
        "default", "Open it", "reply", "Reply", "later", "Later", "x", "X", "y", "Y",
    ]
    .map(String::from)
    .to_vec();
    r.hints.insert("urgency".into(), value(Value::U8(2)));
    r.hints.insert("transient".into(), value(Value::Bool(true)));
    r.expire_timeout = 1000;
    let n = Note::new(7, r, 0);
    assert_eq!(n.summary.len(), sash_text::MAX_TEXT_BYTES);
    assert!(n.default_action);
    // "Open" is one of the actions; all five fit (8 in all, owner 2026-12-20).
    assert_eq!(n.actions.len(), 4);
    let mut r = request("Hi");
    r.actions = (0..12)
        .flat_map(|i| [format!("k{i}"), format!("Label {i}")])
        .collect();
    r.actions
        .splice(0..0, ["default".to_owned(), "Open".to_owned()]);
    assert_eq!(Note::new(2, r, 0).actions.len(), ACTIONS - 1);
    assert_eq!(n.actions[0].key, "reply");
    assert_eq!(n.urgency, Urgency::Critical);
    assert_eq!(n.timeout, None, "critical never expires");
    assert!(n.transient && !n.resident);

    let mut r = request("Hi");
    r.actions = vec!["k".repeat(65), "Long key".into(), "ok".into(), "".into()];
    let n = Note::new(1, r, 0);
    assert!(
        n.actions.is_empty(),
        "a long key and an empty label are dropped"
    );

    // An app's own time is kept within 2 and 30 s.
    let timeouts = [
        (-1, Some(TIMEOUT)),
        (0, None),
        (2500, Some(Duration::from_millis(2500))),
        (1, Some(TIMEOUT_MIN)),
        (600_000, Some(TIMEOUT_MAX)),
    ];
    for (ms, want) in timeouts {
        let mut r = request("Hi");
        r.expire_timeout = ms;
        assert_eq!(Note::new(1, r, 0).timeout, want, "{ms}");
    }
}

#[test]
fn icons_are_names_or_checked_pixels_never_paths() {
    for (name, ok) in [
        ("mail-unread", true),
        ("/etc/passwd", false),
        ("file:///tmp/x.png", false),
        ("../../x", false),
        ("", false),
    ] {
        let mut r = request("Hi");
        r.app_icon = name.into();
        let n = Note::new(1, r, 0);
        assert_eq!(matches!(n.icon, NoteIcon::Name(_)), ok, "{name}");
    }
    let mut r = request("Hi");
    r.hints.insert(
        "desktop-entry".into(),
        value(Value::from("org.example.Mail")),
    );
    assert!(matches!(Note::new(1, r, 0).icon, NoteIcon::Name(_)));

    // image-data: 2 x 1, RGBA, half-transparent red then opaque green.
    let data = vec![255u8, 0, 0, 128, 0, 255, 0, 255];
    match image_data(2, 1, 8, true, 8, 4, &data) {
        Some(NoteIcon::Image {
            width,
            height,
            rgba,
        }) => {
            assert_eq!((width, height), (2, 1));
            assert_eq!(
                &rgba[..],
                &[128, 0, 0, 128, 0, 255, 0, 255],
                "premultiplied"
            );
        }
        _ => panic!("valid image-data refused"),
    }
    // RGB with a padded row.
    assert!(image_data(1, 2, 4, false, 8, 3, &[1, 2, 3, 0, 4, 5, 6]).is_some());
    // Every lie is refused.
    let bad: [(i32, i32, i32, bool, i32, i32, usize); 8] = [
        (0, 1, 4, true, 8, 4, 4),
        (1025, 1, 4100, true, 8, 4, 4100),
        (1, 1, 4, true, 16, 4, 4),
        (1, 1, 4, false, 8, 4, 4),
        (1, 1, 3, true, 8, 3, 3),
        (2, 2, 4, true, 8, 4, 16),
        (2, 2, 8, true, 8, 4, 15),
        (1, 1, -4, true, 8, 4, 4),
    ];
    for (w, h, stride, alpha, bits, channels, len) in bad {
        assert!(
            image_data(w, h, stride, alpha, bits, channels, &vec![0; len]).is_none(),
            "{w}x{h} stride {stride} alpha {alpha} bits {bits} channels {channels} len {len}"
        );
    }
    // Through the hint, as D-Bus sends it.
    let mut r = request("Hi");
    let image = (2i32, 1i32, 8i32, true, 8i32, 4i32, data.clone());
    r.hints
        .insert("image-data".into(), value(Value::from(image)));
    assert!(matches!(Note::new(1, r, 0).icon, NoteIcon::Image { .. }));
}

/// Three toasts at most; a fourth sends the oldest to the list (owner, 2026-12-20),
/// unless it is critical.
#[test]
fn three_toasts_and_a_fourth_sends_the_oldest_to_the_list() {
    let mut c = Center::default();
    for id in 1..=5 {
        c.add(note(id), secs(0));
    }
    assert_eq!(c.shown(), vec![5, 4, 3], "newest at the top");
    let out = c.take();
    assert!(out.changes.contains(&Change::Hidden(1)) && out.changes.contains(&Change::Hidden(2)));
    assert!(out.signals.is_empty(), "the oldest stay in the list");
    assert_eq!(c.len(), 5);
    assert_eq!(c.next_deadline(), Some(TIMEOUT));
    c.tick(TIMEOUT);
    assert!(c.shown().is_empty(), "nothing waits to come back");

    // A critical toast is not pushed away.
    let mut c = Center::default();
    let mut r = request("Battery low");
    r.hints.insert("urgency".into(), value(Value::U8(2)));
    c.add(Note::new(1, r, 0), secs(0));
    for id in 2..=4 {
        c.add(note(id), secs(0));
    }
    assert_eq!(c.shown(), vec![4, 3, 1]);
}

/// A full-screen window: the shown toasts go back to waiting with their time stopped,
/// a critical one is shown again (over it); when it ends the newest three come.
#[test]
fn a_full_screen_window_holds_all_but_critical_toasts() {
    let mut c = Center::default();
    c.add(note(1), secs(0));
    c.take();
    c.set_hold(true, secs(1));
    assert!(c.held() && c.shown().is_empty());
    assert_eq!(c.take().changes, vec![Change::Hidden(1)]);
    for id in 2..=5 {
        c.add(note(id), secs(2));
    }
    assert!(
        c.shown().is_empty() && c.next_deadline().is_none(),
        "time stopped"
    );
    let mut r = request("Battery low");
    r.hints.insert("urgency".into(), value(Value::U8(2)));
    c.add(Note::new(9, r, 0), secs(3));
    assert_eq!(c.shown(), vec![9]);
    c.take();
    // A critical one shown when the hold starts is made again (the other layer).
    c.set_hold(false, secs(4));
    c.take();
    c.set_hold(true, secs(5));
    let out = c.take();
    assert!(out.changes.contains(&Change::Hidden(9)) && out.changes.contains(&Change::Shown(9)));
    c.set_hold(false, secs(10));
    let shown = c.shown();
    assert_eq!(shown.len(), 3);
    assert!(shown.contains(&9) && shown.contains(&5) && shown.contains(&4));
    assert_eq!(
        c.next_deadline(),
        Some(secs(10) + TIMEOUT),
        "their time starts now"
    );
    assert_eq!(c.len(), 6, "the rest are in the list");
}

/// The slide is 233 ms on the design's curve, from where it was drawn.
#[test]
fn a_slide_eases_over_233_ms() {
    let s = Slide::new(21, 121, secs(1));
    assert_eq!(s.at(secs(1)), 21);
    let mid = s.at(secs(1) + Duration::from_millis(116));
    assert!(mid > 71, "ease-out: past halfway at half time ({mid})");
    assert!(!s.done(secs(1) + Duration::from_millis(232)));
    assert_eq!(s.at(secs(1) + SLIDE), 121);
    assert!(s.done(secs(1) + SLIDE));
    // Upwards as well.
    assert_eq!(Slide::new(121, 21, secs(0)).at(secs(5)), 21);
}

#[test]
fn hovering_stops_the_time_and_leaving_restarts_it() {
    let mut c = Center::default();
    c.add(note(1), secs(0));
    c.hover(1, true, secs(1));
    assert_eq!(c.next_deadline(), None);
    c.tick(secs(60));
    assert_eq!(c.shown(), vec![1]);
    c.hover(1, false, secs(60));
    assert_eq!(c.next_deadline(), Some(secs(60) + TIMEOUT));
    c.tick(secs(60) + TIMEOUT);
    assert!(c.shown().is_empty());
}

#[test]
fn closing_dismissing_and_actions_send_their_reasons() {
    let mut c = Center::default();
    for id in 1..=4 {
        c.add(note(id), secs(0));
    }
    c.take();
    c.close(2, secs(1));
    let out = c.take();
    assert_eq!(out.signals, vec![Signal::Closed(2, Reason::Closed)]);
    assert_eq!(out.forget, vec![2]);
    assert_eq!(c.shown(), vec![4, 3], "nothing waited");

    c.dismiss(3, secs(1));
    assert_eq!(c.take().signals, vec![Signal::Closed(3, Reason::Dismissed)]);

    c.press(4, secs(1));
    assert_eq!(c.take().changes, vec![Change::Hidden(4)]);
    c.invoked(4, "reply".into(), "token".into());
    assert_eq!(
        c.take().signals,
        vec![
            Signal::Action {
                id: 4,
                key: "reply".into(),
                token: "token".into()
            },
            Signal::Closed(4, Reason::Dismissed)
        ]
    );

    // A resident notification stays after its action.
    let mut r = request("Playing");
    r.hints.insert("resident".into(), value(Value::Bool(true)));
    c.add(Note::new(9, r, 0), secs(2));
    c.take();
    c.invoked(9, "pause".into(), String::new());
    assert_eq!(c.take().signals.len(), 1);
    assert!(c.note(9).is_some());

    // Unknown ids change nothing.
    c.close(99, secs(3));
    c.dismiss(99, secs(3));
    c.invoked(99, "x".into(), String::new());
    assert_eq!(c.take(), Outcome::default());
}

#[test]
fn a_replacement_updates_in_place() {
    let mut c = Center::default();
    c.add(note(1), secs(0));
    c.take();
    c.add(Note::new(1, request("Again"), 0), secs(3));
    assert_eq!(c.take().changes, vec![Change::Updated(1)]);
    assert_eq!(
        c.next_deadline(),
        Some(secs(3) + TIMEOUT),
        "its time starts again"
    );
    assert_eq!(c.len(), 1);
    // A replacement of an expired one shows it again.
    c.tick(secs(100));
    c.take();
    c.add(Note::new(1, request("Third"), 0), secs(100));
    assert_eq!(c.take().changes, vec![Change::Shown(1)]);
}

#[test]
fn transient_notifications_are_not_kept() {
    let mut c = Center::default();
    let mut r = request("Copied");
    r.hints.insert("transient".into(), value(Value::Bool(true)));
    c.add(Note::new(1, r, 0), secs(0));
    c.tick(TIMEOUT);
    let out = c.take();
    assert_eq!(out.signals, vec![Signal::Closed(1, Reason::Expired)]);
    assert!(c.is_empty());
}

#[test]
fn do_not_disturb_shows_critical_only() {
    let mut c = Center::default();
    c.add(note(1), secs(0));
    c.set_dnd(true, secs(1));
    assert!(c.shown().is_empty(), "a showing banner goes");
    c.add(note(2), secs(2));
    assert!(c.shown().is_empty());
    let mut r = request("Battery low");
    r.hints.insert("urgency".into(), value(Value::U8(2)));
    c.add(Note::new(3, r, 0), secs(2));
    assert_eq!(c.shown(), vec![3]);
    assert_eq!(c.len(), 3, "the quiet ones are kept");
    let mut r = request("Copied");
    r.hints.insert("transient".into(), value(Value::Bool(true)));
    c.take();
    c.add(Note::new(4, r, 0), secs(3));
    assert_eq!(c.take().signals, vec![Signal::Closed(4, Reason::Expired)]);
    c.set_dnd(false, secs(4));
    assert_eq!(c.shown(), vec![3], "nothing comes back");
}

#[test]
fn only_the_last_kept_are_kept() {
    let mut c = Center::default();
    for id in 1..=(KEPT as u32 + 10) {
        c.add(note(id), secs(0));
    }
    assert_eq!(c.len(), KEPT);
    let out = c.take();
    // The oldest kept go; the three shown never do while showing.
    assert_eq!(out.forget.len(), 10);
    assert!(out.forget.contains(&1) && !out.forget.contains(&(KEPT as u32 + 10)));
    assert!(
        out.signals
            .iter()
            .all(|s| matches!(s, Signal::Closed(_, Reason::Expired)))
    );
}

/// Nothing a notification carries shows in a Debug output (logs never see it).
#[test]
fn debug_output_shows_no_content() {
    let mut r = request("SUMMARY-MARK");
    r.app_name = "APP-MARK".into();
    r.body = "<b>BODY-MARK</b> <i>BODY-MARK</i>".into();
    r.actions = vec!["KEY-MARK".into(), "LABEL-MARK".into()];
    r.hints.insert(
        "desktop-entry".into(),
        value(Value::from("org.ENTRY-MARK.App")),
    );
    let n = Note::new(5, r, 0);
    assert!(n.entry.as_deref().is_some_and(|e| e.contains("MARK")));
    let signal = Signal::Action {
        id: 5,
        key: "KEY-MARK".into(),
        token: "TOKEN-MARK".into(),
    };
    let pressed = banner::Pressed::Action("KEY-MARK".into());
    let reply = Signal::Replied {
        id: 5,
        text: "REPLY-MARK".into(),
    };
    let sent = banner::Pressed::Reply("REPLY-MARK".into());
    let incoming = server::Incoming::Notify(Box::new(n.clone()));
    for text in [
        format!("{n:?}"),
        format!("{signal:?}"),
        format!("{pressed:?}"),
        format!("{incoming:?}"),
        format!("{reply:?}"),
        format!("{sent:?}"),
    ] {
        assert!(!text.contains("MARK"), "{text}");
    }
}

/// The list (B4b): every held notification, newest first; Clear all dismisses every
/// one (reason 2), banners included; the revision changes with the list only.
#[test]
fn the_list_is_newest_first_and_clear_all_dismisses_everything() {
    let mut c = Center::default();
    for id in 1..=5 {
        c.add(note(id), secs(0));
    }
    let ids: Vec<u32> = c.list().map(|n| n.id).collect();
    assert_eq!(ids, [5, 4, 3, 2, 1]);
    c.take();
    let revision = c.revision();
    let shown = c.shown();
    c.hover(shown[0], true, secs(1));
    c.tick(secs(1));
    assert_eq!(c.revision(), revision, "a banner's time is not the list");
    c.tick(secs(9));
    assert_eq!(c.revision(), revision, "a banner going is not the list");
    assert_eq!(c.len(), 5, "kept for the list");
    c.take();
    c.clear(secs(10));
    assert!(c.is_empty());
    assert_ne!(c.revision(), revision);
    let out = c.take();
    let mut closed: Vec<u32> = out
        .signals
        .iter()
        .map(|s| match s {
            Signal::Closed(id, Reason::Dismissed) => *id,
            other => panic!("{other:?}"),
        })
        .collect();
    closed.sort();
    assert_eq!(closed, [1, 2, 3, 4, 5]);
    assert!(
        out.changes.contains(&Change::Hidden(shown[0])),
        "the banner still shown goes"
    );
    let mut forget = out.forget;
    forget.sort();
    assert_eq!(forget, [1, 2, 3, 4, 5]);
}

/// The per-app rules (owner, 2026-12-16): read from the setting's value and written
/// back in its canonical form; the desktop-entry hint names the app only when it
/// passes the id check.
#[test]
fn rules_read_and_write_the_setting() {
    let r = rules("a.b=panel,c=off,bad id=off,d=banner,=off,e");
    assert_eq!(r.len(), 2);
    assert_eq!(r["a.b"], Rule::Panel);
    assert_eq!(r["c"], Rule::Off);
    let mut r = r;
    r.insert("Z".into(), Rule::Off);
    r.insert("m".into(), Rule::Banner);
    assert_eq!(rules_value(&r), "Z=off,a.b=panel,c=off");
    assert_eq!(rules_value(&HashMap::new()), "");
    for (hint, want) in [
        ("org.example.Chat.desktop", Some("org.example.Chat")),
        ("org.example.Chat", Some("org.example.Chat")),
        ("../etc/passwd", None),
        ("a b", None),
        ("", None),
    ] {
        let mut q = request("Hi");
        q.app_name = "Mail app".into();
        q.hints
            .insert("desktop-entry".into(), value(Value::from(hint)));
        assert_eq!(Note::new(1, q, 0).entry.as_deref(), want, "{hint:?}");
    }
    // No hint: the app name, when it reads as an id.
    let mut q = request("Hi");
    q.app_name = "discord".into();
    assert_eq!(Note::new(1, q, 0).entry.as_deref(), Some("discord"));
    let mut q = request("Hi");
    q.app_name = "Mail app".into();
    assert_eq!(Note::new(1, q, 0).entry, None);
    let long = "a".repeat(APP_ID_BYTES + 1);
    assert_eq!(app_id(&long), None);
}

/// Panel only keeps a note in the list with no banner (also a critical one, and a
/// replacement of a shown banner takes the banner away); Off keeps nothing and answers
/// "expired" at once (a replacement removes the old one).
#[test]
fn a_rule_keeps_banners_or_notes_away() {
    let mut c = Center::default();
    c.add_ruled(note(1), Rule::Panel, secs(0));
    let out = c.take();
    assert!(out.changes.is_empty(), "no banner");
    assert!(out.signals.is_empty());
    assert_eq!(c.len(), 1, "kept for the list");
    let mut critical = request("Hi");
    critical.hints.insert("urgency".into(), value(Value::U8(2)));
    c.add_ruled(Note::new(2, critical, 0), Rule::Panel, secs(0));
    assert!(
        c.take().changes.is_empty(),
        "the rule holds for critical ones"
    );
    // A shown banner replaced under Panel only goes.
    c.add(note(3), secs(0));
    assert_eq!(c.take().changes, vec![Change::Shown(3)]);
    c.add_ruled(note(3), Rule::Panel, secs(1));
    assert_eq!(c.take().changes, vec![Change::Hidden(3)]);
    assert_eq!(c.len(), 3);
    // Off: nothing kept, closed as expired; the id is forgotten.
    c.add_ruled(note(4), Rule::Off, secs(1));
    let out = c.take();
    assert!(out.changes.is_empty());
    assert_eq!(out.signals, vec![Signal::Closed(4, Reason::Expired)]);
    assert_eq!(out.forget, vec![4]);
    assert_eq!(c.len(), 3);
    // A replacement under Off removes the old note.
    c.add_ruled(note(1), Rule::Off, secs(2));
    let out = c.take();
    assert_eq!(out.signals, vec![Signal::Closed(1, Reason::Expired)]);
    assert!(c.note(1).is_none());
    // Banner is the plain path.
    c.add_ruled(note(5), Rule::Banner, secs(2));
    assert_eq!(c.take().changes, vec![Change::Shown(5)]);
}

/// The body's markup (owner, 2026-12-20): bold, italic and underline are kept as
/// spans; a link keeps its text; the plain body (the list, the lock screen) has no
/// tags; anything else shows as sent.
#[test]
fn the_body_markup_is_read_into_spans() {
    let mut r = request("Hi");
    r.body = "<b>Alex</b> sent <a href=\"https://example.invalid\">a link</a> &amp; <img/>".into();
    let n = Note::new(1, r, 0);
    assert!(n.body == sash_text::ClientText::from("Alex sent a link & <img/>"));
    assert!(!n.styled.is_plain() && n.styled.has_bold());
}

/// A toast takes the pointer on its card only (its shadow lets presses through), and on
/// an open More menu; a click on the card that hits no control is Open.
#[test]
fn a_toast_takes_the_pointer_on_its_card_only() {
    use std::{cell::RefCell, rc::Rc};

    use sash_ui::{Input, Pointer, icon::IconLoader, theme::Theme};

    use super::banner::{Banner, Pressed, SHADOW, WIDTH};
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut r = request("Hi");
    r.actions = ["default", "Open", "a", "A", "b", "B", "c", "C"]
        .map(String::from)
        .to_vec();
    let note = Note::new(1, r, 0);
    let mut b = Banner::with_time(Theme::dark(), true, loader, &note, None);
    let (w, h) = b.size();
    let region = b.input_region();
    assert_eq!(region.len(), 1);
    let card = region[0];
    assert_eq!(
        (card.x, card.y, card.w, card.h),
        (
            SHADOW.left,
            SHADOW.top,
            WIDTH,
            h as i32 - SHADOW.top - SHADOW.bottom
        )
    );
    assert_eq!(w as i32, SHADOW.left + WIDTH + SHADOW.right);
    sash_ui::View::configure(&mut b.ui, (w, h));
    // A click on the card's text: Open.
    let (x, y) = (f64::from(card.x + 120), f64::from(card.y + 40));
    let t = Duration::ZERO;
    b.input(Input::Pointer(Pointer::Motion { x, y }), t);
    b.input(Input::Pointer(Pointer::Press { x, y }), t);
    b.input(Input::Pointer(Pointer::Release { x, y }), t);
    assert_eq!(b.handle(), vec![Pressed::Open]);
    // More opens the menu: the region grows by it.
    b.set_menu_open(true);
    b.take_relaid();
    let region = b.input_region();
    assert_eq!(region.len(), 2);
    assert!(region[1].y > card.bottom() - 13, "under the buttons");
}

/// KDE's inline reply: the `inline-reply` action becomes the reply (its hints name the
/// button and the placeholder); a reply sends NotificationReplied and closes it.
#[test]
fn an_inline_reply_is_read_and_sent() {
    let mut r = request("Alex");
    r.actions = ["default", "", "inline-reply", "Reply", "mute", "Mute"]
        .map(String::from)
        .to_vec();
    r.hints.insert(
        "x-kde-reply-placeholder-text".into(),
        value(Value::from("Answer Alex")),
    );
    let n = Note::new(4, r, 0);
    let reply = n.reply.as_ref().expect("a reply");
    assert_eq!(reply.button.for_assistive_technology(), "Reply");
    assert_eq!(reply.placeholder.for_assistive_technology(), "Answer Alex");
    assert_eq!(n.actions.len(), 1, "the reply is not an ordinary action");
    let mut c = Center::default();
    c.add(n, secs(0));
    c.take();
    // Held while writing: its time does not run.
    c.pin(4, true, secs(0));
    c.tick(secs(60));
    assert!(c.take().changes.is_empty());
    c.replied(4, "See you at noon", secs(61));
    let out = c.take();
    assert_eq!(
        out.signals,
        vec![
            Signal::Replied {
                id: 4,
                text: "See you at noon".into()
            },
            Signal::Closed(4, Reason::Dismissed)
        ]
    );
    assert!(c.note(4).is_none());
}

/// A progress bar (`value`): clamped to 0..100, a `cancel` action beside it, no
/// countdown: it goes only when not updated for 89 s.
#[test]
fn a_progress_bar_has_no_countdown() {
    let mut r = request("Copying");
    r.actions = ["cancel", "Cancel"].map(String::from).to_vec();
    r.hints.insert("value".into(), value(Value::from(140i32)));
    r.expire_timeout = 3000;
    let n = Note::new(2, r, 0);
    assert_eq!(n.value, Some(100));
    assert!(n.cancel);
    assert!(n.actions.is_empty());
    assert_eq!(n.timeout, Some(STALL));
    let mut r = request("Copying");
    r.hints.insert("value".into(), value(Value::from(-3i32)));
    assert_eq!(Note::new(3, r, 0).value, Some(0));
    // A `cancel` action without a value stays an ordinary action.
    let mut r = request("Plain");
    r.actions = ["cancel", "Cancel"].map(String::from).to_vec();
    let n = Note::new(5, r, 0);
    assert!(!n.cancel);
    assert_eq!(n.actions.len(), 1);
}

/// Several from one app pile on one toast (it counts once among the three); the list
/// keeps every one.
#[test]
fn toasts_from_one_app_pile() {
    let mut c = Center::default();
    for id in 1..=3 {
        c.add(Note::new(id, request("Hello"), 0), secs(0));
    }
    let mut other = request("Other");
    other.app_name = "Chat".into();
    c.add(Note::new(9, other, 0), secs(0));
    assert_eq!(c.shown(), vec![9, 3]);
    assert_eq!(c.pile_count(3), 2);
    assert_eq!(c.pile_count(9), 0);
    assert_eq!(c.list().count(), 4);
    // The top of the pile closed: the rest stay in the list, the pile is gone.
    c.dismiss(3, secs(1));
    assert_eq!(c.pile_count(3), 0);
    assert_eq!(c.list().count(), 3);
}

/// What came in during Do not disturb is summed up when it ends (critical ones were
/// shown, so they are not counted); nothing when nothing came.
#[test]
fn do_not_disturb_ends_with_a_summary() {
    let mut c = Center::default();
    c.set_dnd(true, secs(0));
    c.set_dnd(false, secs(1));
    assert!(c.take().summary.is_none(), "nothing came in");
    c.set_dnd(true, secs(1));
    for (id, app) in [(1, "Mail"), (2, "Chat"), (3, "Mail"), (4, "Calendar")] {
        let mut r = request("Hi");
        r.app_name = app.into();
        c.add(Note::new(id, r, 0), secs(2));
    }
    let mut r = request("Battery");
    r.hints.insert("urgency".into(), value(Value::from(2u8)));
    c.add(Note::new(5, r, 0), secs(2));
    c.take();
    c.set_dnd(false, secs(3));
    let summary = c.take().summary.expect("a summary");
    assert_eq!(summary.count, 4);
    let apps: Vec<_> = summary
        .apps
        .iter()
        .map(|a| a.for_assistive_technology())
        .collect();
    assert_eq!(apps, ["Mail", "Chat", "Calendar"]);
    assert!(!format!("{summary:?}").contains("Mail"));
}

/// Sound names are theme names only (never a path); the sound comes from the
/// freedesktop theme by name, category or urgency, and is never a file outside it.
#[test]
fn sounds_are_theme_names_only() {
    assert!(sound_name("message-new-instant"));
    for bad in [
        "",
        "../x",
        "/usr/share/sounds/a.oga",
        "a b",
        "Message",
        "-x",
    ] {
        assert!(!sound_name(bad), "{bad}");
    }
    let mut r = request("Hi");
    r.hints
        .insert("sound-name".into(), value(Value::from("../../etc/passwd")));
    r.hints
        .insert("sound-file".into(), value(Value::from("/tmp/x.oga")));
    let n = Note::new(1, r, 0);
    assert!(n.sound.is_none());
    if let Some((file, why)) = sound_file(&n) {
        assert_eq!(why, Why::NewToast);
        assert!(file.starts_with(SOUND_THEME));
    }
    let mut r = request("Hi");
    r.hints
        .insert("suppress-sound".into(), value(Value::from(true)));
    assert!(Note::new(2, r, 0).suppress_sound);
}

/// Clear leaves what is important (design 81), in the list and on the screen.
#[test]
fn clear_leaves_important_ones() {
    let mut c = Center::default();
    c.add(note(1), secs(0));
    let mut r = request("Battery");
    r.app_name = "Power".into();
    r.hints.insert("urgency".into(), value(Value::from(2u8)));
    c.add(Note::new(2, r, 0), secs(0));
    c.add(note(3), secs(0));
    c.clear(secs(1));
    assert_eq!(c.list().map(|n| n.id).collect::<Vec<_>>(), [2]);
    assert_eq!(c.shown(), [2]);
}

/// Design 81: the time gives way to Close while the pointer is on the card (always for an
/// important one); the app's name is not drawn but a screen reader hears it.
#[test]
fn close_comes_with_the_pointer() {
    use std::{cell::RefCell, rc::Rc};

    use sash_ui::{Input, Pointer, Text, icon::IconLoader, theme::Theme};

    use super::banner::{Banner, Pressed};
    let make = |r: Request| {
        let loader = Rc::new(RefCell::new(IconLoader::system()));
        let time = Some("now".to_owned());
        let mut b = Banner::with_time(Theme::dark(), true, loader, &Note::new(1, r, 0), time);
        let size = b.size();
        sash_ui::View::configure(&mut b.ui, size);
        b
    };
    let close = |b: &Banner| {
        b.ui.semantics()
            .iter()
            .find(|s| matches!(s.name, Some(Text::Own(n)) if n == "Close notification"))
            .map(|s| b.ui.tree().get(s.id).unwrap().rect())
    };
    let at = |b: &mut Banner, x: i32, y: i32, press: bool| {
        let (x, y) = (f64::from(x), f64::from(y));
        let t = Duration::ZERO;
        b.input(Input::Pointer(Pointer::Motion { x, y }), t);
        if press {
            b.input(Input::Pointer(Pointer::Press { x, y }), t);
            b.input(Input::Pointer(Pointer::Release { x, y }), t);
        }
        b.handle()
    };
    let mut b = make(request("Hi"));
    let card = b.input_region()[0];
    assert!(close(&b).is_none(), "the time shows");
    at(&mut b, card.x + 100, card.y + 20, false);
    let r = close(&b).expect("Close, pointed at");
    assert_eq!((r.w, r.h, card.right() - r.right()), (21, 21, 13));
    assert_eq!(at(&mut b, r.x + 10, r.y + 10, true), vec![Pressed::Close]);
    b.input(Input::Pointer(Pointer::Leave), Duration::ZERO);
    assert!(close(&b).is_none());
    let mail = ClientText::from("Mail").prefixed("Notification from");
    assert!(
        b.ui.semantics()
            .iter()
            .any(|s| matches!(s.name, Some(Text::Client(n)) if *n == mail))
    );
    let mut r = request("Battery");
    r.hints.insert("urgency".into(), value(Value::from(2u8)));
    assert!(
        close(&make(r)).is_some(),
        "an important one's is always there"
    );
}

/// Something under way: the body's second line is how far it is; without a bar the body
/// stays whole.
#[test]
fn a_bars_second_line_is_how_far_it_is() {
    let mut r = request("Copying");
    r.body = "To Archive\n1.2 of 3.4 GB".into();
    let n = Note::new(1, r, 0);
    assert!(n.detail.is_empty());
    let mut r = request("Copying");
    r.body = "To Archive\n1.2 of 3.4 GB".into();
    r.hints.insert("value".into(), value(Value::from(36i32)));
    let n = Note::new(1, r, 0);
    assert!(n.body == ClientText::from("To Archive"));
    assert!(n.detail == ClientText::from("1.2 of 3.4 GB"));
}

fn urgent(id: u32) -> Note {
    let mut n = note(id);
    n.urgency = Urgency::Critical;
    n
}

/// A sound belongs to a toast that comes on the screen (owner, 2026-12-24: pops with
/// nothing to see): none when a note arrives behind a full-screen window, or waits for
/// room; once when it shows; never again when it comes back.
#[test]
fn a_toast_may_sound_only_when_it_shows() {
    let mut c = Center::default();
    c.add(note(1), secs(0));
    assert_eq!(c.take().chimes, vec![1]);
    c.set_hold(true, secs(1));
    c.add(note(2), secs(1));
    c.add(note(3), secs(1));
    assert!(c.take().chimes.is_empty(), "held: nothing to see");
    c.add(urgent(9), secs(2));
    assert_eq!(c.take().chimes, vec![9], "a critical one shows over it");
    c.set_hold(false, secs(3));
    let out = c.take();
    assert!(
        out.changes.contains(&Change::Shown(9)),
        "on the other layer"
    );
    assert_eq!(
        out.chimes,
        vec![2, 3],
        "new on the screen now; 9 did already"
    );
    c.set_hold(true, secs(4));
    c.set_hold(false, secs(5));
    let out = c.take();
    assert!(out.changes.contains(&Change::Shown(3)));
    assert!(out.chimes.is_empty(), "back again: heard already");
    // Waiting for room behind three critical ones.
    let mut c = Center::default();
    for id in 1..=3 {
        c.add(urgent(id), secs(0));
    }
    c.take();
    c.add(note(4), secs(1));
    assert!(c.take().chimes.is_empty(), "no room yet");
    c.dismiss(1, secs(2));
    assert_eq!(c.take().chimes, vec![4]);
}

/// Changes in place are silent: a shown toast, progress, and one from the list that
/// shows again.
#[test]
fn an_update_never_sounds() {
    let mut c = Center::default();
    c.add(note(1), secs(0));
    c.take();
    for step in 0..3 {
        let mut n = note(1);
        n.value = Some(step * 30);
        c.add(n, secs(1));
        assert!(c.take().chimes.is_empty(), "progress");
    }
    c.add(note(1), secs(2));
    c.tick(secs(100));
    c.take();
    c.add(note(1), secs(100));
    let out = c.take();
    assert_eq!(out.changes, vec![Change::Shown(1)]);
    assert!(out.chimes.is_empty(), "from the list again");
}

/// Nothing to see, nothing to hear: closed at once by its app, quiet, held and then
/// sent to the list, and the Now playing toast always.
#[test]
fn what_never_shows_never_sounds() {
    let mut c = Center::default();
    c.add(note(1), secs(0));
    c.close(1, secs(0));
    assert!(c.take().chimes.is_empty(), "closed at once");
    c.add_ruled(note(2), Rule::Panel, secs(0));
    c.add_ruled(note(3), Rule::Off, secs(0));
    assert!(c.take().chimes.is_empty(), "Panel only and Off");
    c.set_hold(true, secs(1));
    c.add(note(4), secs(1));
    c.add_ruled(note(4), Rule::Panel, secs(1));
    c.add(note(5), secs(1));
    c.set_dnd(true, secs(1));
    c.add(note(6), secs(1));
    c.set_dnd(false, secs(2));
    c.set_hold(false, secs(2));
    // Shown again by an update: they were quiet news once.
    for id in [4, 5, 6] {
        c.add(note(id), secs(3));
    }
    assert!(c.take().chimes.is_empty(), "went to the list unheard");
    let mut c = Center::default();
    let mut song = note(7);
    song.media = true;
    c.add(song, secs(0));
    let out = c.take();
    assert_eq!(out.changes, vec![Change::Shown(7)]);
    assert!(out.chimes.is_empty(), "Now playing");
}

/// A sound stuck on the sound server is stopped, by the process we started.
#[test]
fn a_stuck_sound_is_stopped() {
    let mut child = std::process::Command::new("/bin/sleep")
        .arg("30")
        .spawn()
        .expect("sleep");
    let began = std::time::Instant::now();
    wait_or_stop(&mut child, Duration::from_millis(100));
    assert!(began.elapsed() < Duration::from_secs(10));
    assert!(child.try_wait().expect("its end").is_some(), "gone");
}

/// The log's words are fixed, one for each cause.
#[test]
fn a_sounds_reason_is_fixed_words() {
    let mut n = note(1);
    n.category = Some("x-player.song".into());
    assert!(!known_category(&n), "a player's own category is no message");
    n.category = Some("im.received".into());
    assert!(known_category(&n));
    n.category = None;
    let why = |n: &Note| sound_file(n).map(|(_, why)| why.words());
    if why(&n).is_none() {
        eprintln!("skipped: the sound theme is not installed");
        return;
    }
    assert_eq!(why(&n), Some("new toast"));
    n.urgency = Urgency::Critical;
    assert_eq!(why(&n), Some("critical"));
    n.category = Some("email.arrived".into());
    assert_eq!(why(&n), Some("category"));
    n.sound = Some("bell".into());
    assert_eq!(why(&n), Some("named by the app"));
}

/// A toast's shadow is not drawn where another toast is (it once lay as a grey band on
/// the light glass of the next one), and is still there beside it.
#[test]
fn a_shadow_leaves_the_other_toasts_clear() {
    use std::{cell::RefCell, rc::Rc};

    use sash_ui::{Canvas, Rect, View, icon::IconLoader, theme::Theme};

    use super::banner::{Banner, GAP, SHADOW, WIDTH};
    let loader = Rc::new(RefCell::new(IconLoader::system()));
    let mut b = Banner::with_time(Theme::light(), true, loader, &note(1), None);
    let (w, h) = b.size();
    View::configure(&mut b.ui, (w, h));
    let card = b.card_height();
    let drawn = |b: &mut Banner| {
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        let clip = Rect::new(0, 0, w as i32, h as i32);
        let mut canvas = Canvas::new(&mut pixels, w, h, clip).expect("canvas");
        b.ui.draw(&mut canvas);
        pixels
    };
    let alpha = |pixels: &[u8], x: i32, y: i32| pixels[((y * w as i32 + x) * 4 + 3) as usize];
    let next = SHADOW.top + card + GAP;
    let (inside, gap, beside) = (
        (SHADOW.left + WIDTH / 2, next + 5),
        (SHADOW.left + WIDTH / 2, next - GAP / 2),
        (SHADOW.left - 10, next + 5),
    );
    let alone = drawn(&mut b);
    assert!(alpha(&alone, inside.0, inside.1) > 20, "a shadow under it");
    let other = b.shapes()[0].0;
    let other = Rect::new(0, card + GAP, other.w, other.h);
    assert!(b.set_others(vec![(other, super::banner::RADIUS)]));
    assert!(
        !b.set_others(vec![(other, super::banner::RADIUS)]),
        "the same"
    );
    let stacked = drawn(&mut b);
    assert_eq!(
        alpha(&stacked, inside.0, inside.1),
        0,
        "none on the next card"
    );
    for (x, y) in [gap, beside] {
        assert_eq!(alpha(&stacked, x, y), alpha(&alone, x, y), "kept around it");
    }
}
