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

fn note(id: u32) -> Note {
    Note::new(id, request("Hello"), 0)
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
    // "Open" takes one of the three slots.
    assert_eq!(n.actions.len(), ACTIONS - 1);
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

    let timeouts = [
        (-1, Some(TIMEOUT)),
        (0, None),
        (2500, Some(Duration::from_millis(2500))),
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

#[test]
fn banners_show_three_and_the_rest_wait() {
    let mut c = Center::default();
    for id in 1..=5 {
        c.add(note(id), secs(0));
    }
    assert_eq!(c.shown(), vec![3, 2, 1], "newest at the top");
    let out = c.take();
    assert_eq!(out.changes, (1..=3).map(Change::Shown).collect::<Vec<_>>());
    assert!(out.signals.is_empty());
    assert_eq!(c.next_deadline(), Some(TIMEOUT));

    // Their time is up: they go (kept), the waiting ones come, oldest first.
    c.tick(TIMEOUT);
    assert_eq!(c.shown(), vec![5, 4]);
    let out = c.take();
    assert!(out.changes.contains(&Change::Hidden(1)) && out.changes.contains(&Change::Shown(4)));
    assert!(
        out.signals.is_empty(),
        "an expired banner stays in the list"
    );
    assert_eq!(c.len(), 5);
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
    assert!(
        out.changes.contains(&Change::Shown(4)),
        "the waiting one moves up"
    );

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
    // The three shown first are never dropped while showing; the oldest waiting are.
    assert_eq!(out.forget.len(), 10);
    assert!(!out.forget.contains(&1) && out.forget.contains(&4));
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
    r.body = "BODY-MARK".into();
    r.actions = vec!["KEY-MARK".into(), "LABEL-MARK".into()];
    let n = Note::new(5, r, 0);
    let signal = Signal::Action {
        id: 5,
        key: "KEY-MARK".into(),
        token: "TOKEN-MARK".into(),
    };
    let pressed = banner::Pressed::Action("KEY-MARK".into());
    let incoming = server::Incoming::Notify(Box::new(n.clone()));
    for text in [
        format!("{n:?}"),
        format!("{signal:?}"),
        format!("{pressed:?}"),
        format!("{incoming:?}"),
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
