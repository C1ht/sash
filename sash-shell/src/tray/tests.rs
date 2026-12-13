// SPDX-License-Identifier: Apache-2.0

use super::*;

fn item(key: u64, status: Status) -> Item {
    Item {
        key,
        id: ClientText::from("app"),
        title: ClientText::from("App"),
        status,
        icon: NoteIcon::None,
        attention_icon: NoteIcon::None,
        item_is_menu: false,
        has_menu: false,
    }
}

/// A solid pixmap entry of `w` x `h` in ARGB (network order).
fn solid(w: i32, h: i32, argb: [u8; 4]) -> (i32, i32, Vec<u8>) {
    (w, h, argb.repeat((w * h) as usize))
}

#[test]
fn the_capsule_shows_three_and_never_a_passive_item() {
    let items = vec![
        item(1, Status::Active),
        item(2, Status::Passive),
        item(3, Status::NeedsAttention),
        item(4, Status::Active),
        item(5, Status::Active),
    ];
    let (shown, hidden) = split(&items);
    let keys = |v: &[&Item]| v.iter().map(|i| i.key).collect::<Vec<_>>();
    assert_eq!(keys(&shown), [1, 3, 4]);
    assert_eq!(keys(&hidden), [2, 5]);
    let (shown, hidden) = split(&items[..1]);
    assert_eq!(
        (shown.len(), hidden.len()),
        (1, 0),
        "no chevron for one item"
    );
    let passive = [item(1, Status::Passive)];
    let (shown, hidden) = split(&passive);
    assert_eq!(
        (shown.len(), hidden.len()),
        (0, 1),
        "only under the chevron"
    );
}

#[test]
fn a_pixmap_is_checked_chosen_and_premultiplied() {
    // Wrong lengths, a zero side and a huge side are skipped; of the rest the
    // smallest at least 42 wide is chosen.
    let entries = vec![
        (16, 16, vec![0; 3]),
        (0, 16, Vec::new()),
        (2048, 1, vec![0; 2048 * 4]),
        solid(16, 16, [255, 1, 2, 3]),
        solid(64, 64, [128, 255, 0, 0]),
        solid(48, 48, [255, 0, 255, 0]),
    ];
    match pixmap(&entries) {
        NoteIcon::Image {
            width,
            height,
            rgba,
        } => {
            assert_eq!((width, height), (48, 48));
            assert_eq!(&rgba[..4], &[0, 255, 0, 255], "ARGB to RGBA");
        }
        other => panic!("{other:?}"),
    }
    // Only small ones: the largest. Premultiplied: half alpha halves the colour.
    match pixmap(&[
        solid(16, 16, [128, 255, 0, 0]),
        solid(22, 22, [128, 255, 0, 0]),
    ]) {
        NoteIcon::Image { width, rgba, .. } => {
            assert_eq!(width, 22);
            assert_eq!(&rgba[..4], &[128, 0, 0, 128]);
        }
        other => panic!("{other:?}"),
    }
    // A large one is kept at most 89 square.
    match pixmap(&[solid(512, 256, [255, 9, 9, 9])]) {
        NoteIcon::Image { width, height, .. } => assert_eq!((width, height), (89, 45)),
        other => panic!("{other:?}"),
    }
    assert!(matches!(pixmap(&[]), NoteIcon::None));
    // Only the first eight entries are looked at.
    let mut many: Vec<_> = (0..8).map(|_| (1, 1, vec![0; 3])).collect();
    many.push(solid(42, 42, [255, 0, 0, 0]));
    assert!(matches!(pixmap(&many), NoteIcon::None));
}

#[test]
fn icon_names_are_never_paths_and_attention_shows_its_icon() {
    assert!(matches!(icon_name("/usr/share/x.png"), NoteIcon::None));
    assert!(matches!(icon_name("file:///x.png"), NoteIcon::None));
    assert!(matches!(icon_name("discord"), NoteIcon::Name(_)));
    let mut i = item(1, Status::NeedsAttention);
    i.icon = icon_name("app");
    assert!(
        matches!(i.shown_icon(), NoteIcon::Name(_)),
        "no attention icon"
    );
    i.attention_icon = pixmap(&[solid(42, 42, [255, 0, 0, 0])]);
    assert!(matches!(i.shown_icon(), NoteIcon::Image { .. }));
    i.status = Status::Active;
    assert!(matches!(i.shown_icon(), NoteIcon::Name(_)));
}
