// SPDX-License-Identifier: Apache-2.0

//! Files in groups (docs/design.md, "FILES", "Groups"), in a window without a
//! compositor: the headings of each sorting, folding, "Select all", the keyboard, the
//! screen reader, a search, the Trash, midnight, and a new file coming in. Everything is
//! made up, under the temporary directory, with a time of the test's own.
//!
//! `SASH_GROUPS_PICTURES=<folder>` with `--ignored pictures` draws the window as it is
//! in every state into that folder.

use std::{
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};

use sash_files::{
    app::{FilesApp, MenuKind, Place},
    listing::SortBy,
    mime::Mime,
};
use sash_ui::{
    Input, Key, Modifiers, NodeId, Pointer, Rect, Text, icon::IconLoader, tree::AccessRole,
};

#[path = "../../sash-ui/tests/support/gliding.rs"]
mod gliding;
use gliding::{Smooth, Window, ms};

/// Thursday, 5 November 2026, 12:00 UTC.
const NOW: i64 = 1_793_880_000;
const DAY: i64 = 86_400;
const SIZE: (i32, i32) = (1100, 700);

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("sash-files-groups-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn home(&self) -> PathBuf {
        self.0.join("alex")
    }

    fn downloads(&self) -> PathBuf {
        self.home().join("Downloads")
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// A file (or a folder, with no dot) of `size`, changed `days` ago. Holes: a large one
/// takes no room.
fn made(dir: &Path, name: &str, size: u64, days: i64) {
    let path = dir.join(name);
    if name.contains('.') {
        std::fs::File::create(&path).unwrap().set_len(size).unwrap();
    } else {
        std::fs::create_dir_all(&path).unwrap();
    }
    let at = SystemTime::UNIX_EPOCH + Duration::from_secs((NOW - days * DAY) as u64);
    let file = std::fs::File::open(&path).unwrap();
    file.set_modified(at).unwrap();
}

/// The board's download folder, or nearly.
const FILES: &[(&str, u64, i64)] = &[
    ("Invoice 1042.pdf", 212_000, 0),
    ("Harbour at dusk.jpg", 4_100_000, 0),
    ("Meeting notes.odt", 31_000, 1),
    ("Holiday photos", 0, 1),
    ("City walk.mp4", 1_400_000_000, 2),
    ("Font pack.zip", 18_000_000, 3),
    ("Rooftop.jpg", 3_200_000, 6),
    ("Budget.ods", 44_000, 8),
    ("Old projects", 0, 9),
    ("Concert tickets.pdf", 380_000, 20),
    ("Logo pack.zip", 7_400_000, 24),
    ("Podcast episode.mp3", 48_000_000, 60),
    ("Editor.AppImage", 142_000_000, 62),
    ("Lease.pdf", 910_000, 330),
    ("Backup.bin", 260_000_000, 420),
];

fn mime(root: &Path) -> Mime {
    let dir = root.join("mime");
    std::fs::create_dir_all(&dir).unwrap();
    let globs = "50:image/jpeg:*.jpg\n50:text/plain:*.txt\n50:application/pdf:*.pdf\n\
        50:application/vnd.oasis.opendocument.text:*.odt\n\
        50:application/vnd.oasis.opendocument.spreadsheet:*.ods\n\
        50:video/mp4:*.mp4\n50:audio/mpeg:*.mp3\n50:application/zip:*.zip\n\
        50:application/vnd.appimage:*.AppImage\n";
    std::fs::write(dir.join("globs2"), globs).unwrap();
    Mime::load(&dir)
}

/// A window on `dir`, which has been read.
fn window(s: &Scratch, dir: &Path, size: (i32, i32), scale: f32) -> Window<FilesApp> {
    let mut app = FilesApp::new(
        Some(s.home()),
        Place::Folder(dir.to_path_buf()),
        Some(s.0.join("state/files")),
    )
    .with_mime(mime(&s.0))
    .with_loader(IconLoader::new(vec![], vec![], "none", false));
    app.launch = false;
    app.inline = true;
    app.time_for_tests = Some(NOW);
    app.set_size(size);
    app.set_surface_for_tests(gliding::SURFACE);
    app.ui.set_scale(scale);
    let mut w = Window::new(app, gliding::SURFACE, size);
    let px = |v: i32| (v as f32 * scale).round() as u32;
    (w.size, w.scale) = ((px(size.0), px(size.1)), scale);
    w.app.show(dir);
    w
}

fn downloads(tag: &str) -> (Scratch, Window<FilesApp>) {
    let s = Scratch::new(tag);
    std::fs::create_dir_all(s.downloads()).unwrap();
    for (name, size, days) in FILES {
        made(&s.downloads(), name, *size, *days);
    }
    let w = window(&s, &s.downloads(), SIZE, 1.0);
    (s, w)
}

fn headings(app: &FilesApp) -> Vec<String> {
    let said = |(title, count): (Text, usize)| match title {
        Text::Own(t) => format!("{t} {count}"),
        Text::Client(_) => format!("a folder {count}"),
    };
    app.headings().into_iter().map(said).collect()
}

fn names(app: &FilesApp) -> Vec<String> {
    let all = 0..app.shown.len();
    all.map(|i| app.item_name(i).unwrap()).collect()
}

fn index(app: &FilesApp, name: &str) -> usize {
    names(app).iter().position(|n| n == name).unwrap()
}

fn rect(w: &Window<FilesApp>, node: NodeId) -> Rect {
    w.app.ui.tree().get(node).unwrap().rect()
}

fn click(w: &mut Window<FilesApp>, node: NodeId) {
    let r = rect(w, node);
    let (x, y) = (f64::from(r.x + r.w / 2), f64::from(r.y + r.h / 2));
    w.input(Input::Pointer(Pointer::Motion { x, y }));
    w.input(Input::Pointer(Pointer::Press { x, y }));
    w.input(Input::Pointer(Pointer::Release { x, y }));
    w.settle();
}

fn key(w: &mut Window<FilesApp>, key: Key) {
    w.input(Input::Key(key));
    w.settle();
}

fn held(w: &mut Window<FilesApp>, ctrl: bool, shift: bool) {
    let alt = false;
    w.input(Input::Modifiers(Modifiers { ctrl, shift, alt }));
}

fn chosen(app: &FilesApp) -> Vec<String> {
    let all = names(app);
    app.selected.iter().map(|&i| all[i].clone()).collect()
}

fn sort(w: &mut Window<FilesApp>, by: SortBy) {
    let name = match by {
        SortBy::Name => "Name",
        SortBy::Modified => "Date",
        SortBy::Size => "Size",
        SortBy::Kind => "Kind",
    };
    w.app.menu_choose(MenuKind::Background, name);
    w.settle();
}

#[test]
fn every_sorting_has_its_headings() {
    let (_s, mut w) = downloads("sortings");
    assert_eq!(
        headings(&w.app),
        [
            "Today 2",
            "Yesterday 2",
            "Earlier this week 2",
            "Last week 3",
            "October 2",
            "September 2",
            "2025 2"
        ]
    );
    for (by, expected) in [
        (SortBy::Name, vec!["Folders 2", "Files 13"]),
        (
            SortBy::Kind,
            vec![
                "Folders 2",
                "Documents 2",
                "PDF documents 3",
                "Pictures 2",
                "Videos 1",
                "Music 1",
                "Archives 2",
                "Programs 1",
                "Other 1",
            ],
        ),
        (
            SortBy::Size,
            vec![
                "Folders 2",
                "Over 1 GB 1",
                "100 MB to 1 GB 2",
                "10 to 100 MB 2",
                "1 to 10 MB 3",
                "Under 1 MB 5",
            ],
        ),
    ] {
        sort(&mut w, by);
        assert_eq!(headings(&w.app), expected);
        assert!(w.app.ui.layout_issues().is_empty());
    }
    // Icons have the same ones, and each starts a row of its own.
    let icons = w.app.control("Show as icons").unwrap();
    click(&mut w, icons);
    sort(&mut w, SortBy::Modified);
    assert_eq!(headings(&w.app).len(), 7);
    let (today, _) = w.app.heading_nodes(0).unwrap();
    let (yesterday, _) = w.app.heading_nodes(1).unwrap();
    let cell = |i| rect(&w, w.app.item_node(i).unwrap());
    assert_eq!(cell(0).x, cell(2).x);
    assert_eq!(cell(0).y - rect(&w, today).y, 34 + 5);
    let below = cell(0).y + cell(0).h;
    assert_eq!(rect(&w, yesterday).y - below, 13);
}

/// Off in the menu: remembered for this folder only.
#[test]
fn groups_are_turned_off_for_one_folder() {
    let (s, mut w) = downloads("off");
    w.app.menu_choose(MenuKind::Background, "Show in groups");
    assert!(headings(&w.app).is_empty());
    assert_eq!(names(&w.app)[2..5].len(), 3);
    let again = window(&s, &s.downloads(), SIZE, 1.0);
    assert!(headings(&again.app).is_empty());
    let other = s.home().join("Other");
    std::fs::create_dir_all(other.join("Inside")).unwrap();
    made(&other, "a.txt", 1, 0);
    let other = window(&s, &other, SIZE, 1.0);
    assert_eq!(headings(&other.app), ["Folders 1", "Files 1"]);
    // The menu says so, and what the order is called.
    let rows = |w: &mut Window<FilesApp>| -> Vec<&'static str> {
        let all = w.app.menu_labels(MenuKind::Background);
        all.into_iter().map(|r| r.0).collect()
    };
    let first = rows(&mut w);
    let from = first.iter().position(|r| *r == "Name").unwrap();
    assert_eq!(
        first[from..from + 6],
        [
            "Name",
            "Date",
            "Size",
            "Kind",
            "Newest first",
            "Show in groups"
        ]
    );
    sort(&mut w, SortBy::Size);
    assert!(rows(&mut w).contains(&"Reverse order"));
}

#[test]
fn one_group_has_no_heading() {
    let s = Scratch::new("one");
    let dir = s.home().join("Papers");
    std::fs::create_dir_all(&dir).unwrap();
    made(&dir, "a.txt", 1, 0);
    made(&dir, "b.txt", 1, 1);
    let mut w = window(&s, &dir, SIZE, 1.0);
    assert!(headings(&w.app).is_empty());
    assert!(w.app.heading_nodes(0).is_none());
    sort(&mut w, SortBy::Modified);
    assert_eq!(headings(&w.app), ["Today 1", "Yesterday 1"]);
}

#[test]
fn a_heading_folds_and_selects_its_group() {
    let (_s, mut w) = downloads("fold");
    let (_, all) = w.app.heading_nodes(1).unwrap();
    click(&mut w, all);
    let yesterday = ["Meeting notes.odt", "Holiday photos"];
    assert_eq!(chosen(&w.app).len(), 2);
    assert!(
        yesterday
            .iter()
            .all(|n| chosen(&w.app).contains(&(*n).into()))
    );
    // With Ctrl another group joins it.
    held(&mut w, true, false);
    let (_, all) = w.app.heading_nodes(0).unwrap();
    click(&mut w, all);
    held(&mut w, false, false);
    assert_eq!(w.app.selected.len(), 4);
    // Folded away: gone from the list and from what is selected; the heading stays.
    let (head, _) = w.app.heading_nodes(1).unwrap();
    let y = rect(&w, head).y;
    click(&mut w, head);
    assert_eq!(w.app.selected.len(), 2);
    let (head, _) = w.app.heading_nodes(1).unwrap();
    assert_eq!(rect(&w, head).y, y);
    assert!(w.app.item_node(2).is_none() && w.app.item_node(4).is_some());
    let node = w.app.ui.tree().get(head).unwrap();
    let access = node.access_details().unwrap();
    assert!(matches!(access.role, Some(AccessRole::Heading(2))));
    assert_eq!(access.expanded, Some(false));
    let said = |w: &Window<FilesApp>, name: &'static str| w.app.control(name).is_some();
    assert!(said(&w, "Yesterday, 2 items") && said(&w, "Select all of Yesterday"));
    // Ctrl+A takes everything, and "Select all" of a folded group its files.
    w.input(Input::Shortcut('a'));
    assert_eq!(w.app.selected.len(), FILES.len());
    let (_, all) = w.app.heading_nodes(1).unwrap();
    click(&mut w, all);
    assert_eq!(w.app.selected.len(), 2);
    // Searching opens it again.
    w.app.search_for("notes");
    w.settle();
    assert!(names(&w.app).contains(&"Meeting notes.odt".to_owned()));
    assert!(w.app.item_node(0).is_some());
    w.app.toggle_search();
    w.settle();
    assert!(w.app.item_node(2).is_some());
    // And coming back later does.
    let (head, _) = w.app.heading_nodes(0).unwrap();
    click(&mut w, head);
    assert!(w.app.item_node(0).is_none());
    w.app.go_up();
    w.app.go_back();
    w.settle();
    assert!(w.app.item_node(0).is_some());
}

/// The heading at the top of a group that is folded there stays at the top.
#[test]
fn folding_at_the_top_keeps_the_heading() {
    let _on = Smooth::on();
    let (s, _) = downloads("fold-top");
    let mut w = window(&s, &s.downloads(), (1100, 500), 1.0);
    w.point((700.0, 400.0));
    w.wheel(260.0);
    w.settle();
    let offset = w.app.ui.scroll_offset("files.items").unwrap().0;
    assert!(offset > 100);
    let top = rect(&w, w.app.heading_nodes(2).unwrap().0).y;
    let list = (0..15).find_map(|i| w.app.item_node(i)).unwrap();
    assert!(rect(&w, list).y >= 0);
    let (head, _) = w.app.heading_nodes(2).unwrap();
    click(&mut w, head);
    let (head, _) = w.app.heading_nodes(2).unwrap();
    assert_eq!(rect(&w, head).y, top);
}

#[test]
fn the_keyboard_passes_headings_and_reaches_them() {
    let _on = Smooth::on();
    let (_s, mut w) = downloads("keys");
    let focused = |w: &Window<FilesApp>| {
        let f = w.app.ui.focused()?;
        match w.app.ui.tree().get(f)?.name()? {
            Text::Own(t) => Some(t.to_string()),
            Text::Client(_) => Some("a file".into()),
        }
    };
    key(&mut w, Key::Down);
    for _ in 0..2 {
        key(&mut w, Key::Down);
    }
    // Two in Today: the third is Yesterday's first.
    assert_eq!(w.app.cursor, Some(2));
    key(&mut w, Key::Tab);
    assert_eq!(focused(&w).unwrap(), "Earlier this week, 2 items");
    key(&mut w, Key::BackTab);
    assert_eq!(focused(&w).unwrap(), "a file");
    key(&mut w, Key::BackTab);
    assert_eq!(focused(&w).unwrap(), "Select all of Yesterday");
    key(&mut w, Key::BackTab);
    assert_eq!(focused(&w).unwrap(), "Yesterday, 2 items");
    key(&mut w, Key::Enter);
    assert!(w.app.item_node(2).is_none());
    assert_eq!(focused(&w).unwrap(), "Yesterday, 2 items");
    // Past what is folded away, both ways.
    key(&mut w, Key::Down);
    assert_eq!(w.app.cursor, Some(4));
    key(&mut w, Key::Up);
    assert_eq!(w.app.cursor, Some(1));
    held(&mut w, false, true);
    key(&mut w, Key::Down);
    held(&mut w, false, false);
    assert_eq!(chosen(&w.app).len(), 2, "not what is folded between them");
    // To the end: every heading comes into sight, then the way out.
    key(&mut w, Key::End);
    assert_eq!(w.app.cursor, Some(14));
    key(&mut w, Key::Home);
    let mut seen = Vec::new();
    for _ in 0..20 {
        key(&mut w, Key::Tab);
        let f = w.app.ui.focused().unwrap();
        assert!(w.app.ui.fully_shown(f));
        seen.extend(focused(&w));
    }
    let heads = seen.iter().filter(|s| s.ends_with("items")).count();
    assert!(heads >= 6, "{seen:?}");
    assert!(seen.iter().any(|s| s.starts_with("2025")));
    // Up to a row under a heading that stays: never behind it.
    let any = (0..15).rev().find_map(|i| w.app.item_node(i)).unwrap();
    click(&mut w, any);
    key(&mut w, Key::End);
    for _ in 0..14 {
        key(&mut w, Key::Up);
        if let Some(c) = w.app.cursor {
            let r = rect(&w, w.app.item_node(c).unwrap());
            for g in 0..7 {
                if let Some((h, _)) = w.app.heading_nodes(g) {
                    assert!(rect(&w, h).intersect(&r).is_empty(), "item {c} under {g}");
                }
            }
        }
    }
    assert_eq!(w.app.cursor, Some(0));
}

#[test]
fn a_search_is_grouped_by_place_and_the_trash_by_day() {
    let (s, mut w) = downloads("places");
    let inside = s.downloads().join("Holiday photos");
    made(&inside, "Lease copy.pdf", 5, 0);
    std::fs::create_dir_all(inside.join("Deep")).unwrap();
    made(&inside.join("Deep"), "Lease 2.pdf", 5, 0);
    w.app.search_for("lease");
    w.settle();
    assert_eq!(headings(&w.app), ["This folder 1", "a folder 2"]);
    let shown = format!("{:?}", w.app.headings());
    assert!(!shown.contains("Holiday"));

    let trash = s.home().join(".local/share/Trash");
    let (files, info) = (trash.join("files"), trash.join("info"));
    std::fs::create_dir_all(&files).unwrap();
    std::fs::create_dir_all(&info).unwrap();
    for (name, days) in [("a.txt", 0), ("b.txt", 0), ("c.txt", 1), ("d.txt", 700)] {
        // Changed long before: only when it was deleted counts.
        made(&files, name, 5, 3000);
        let text = sash_files::ops::info_text(&s.home().join(name), NOW - days * DAY);
        std::fs::write(info.join(format!("{name}.trashinfo")), text).unwrap();
    }
    made(&files, "lost.txt", 5, 1);
    let mut w = window(&s, &files, SIZE, 1.0);
    assert_eq!(
        headings(&w.app),
        ["Today 2", "Yesterday 2", "2024 1"],
        "one with no date by its own"
    );
    let list = w.app.control("Show as a list").unwrap();
    click(&mut w, list);
    sort(&mut w, SortBy::Modified);
    assert_eq!(headings(&w.app), ["Today 2", "Yesterday 2", "2024 1"]);
}

#[test]
fn after_midnight_today_is_yesterday() {
    let (_s, mut w) = downloads("midnight");
    w.app.time_for_tests = Some(NOW + DAY);
    // Looked at: a touch of the mouse is enough.
    w.point((700.0, 600.0));
    assert_eq!(
        headings(&w.app)[..2],
        ["Yesterday 2", "Earlier this week 4"]
    );
    assert!(w.app.ui.layout_issues().is_empty());
}

#[test]
fn a_new_file_slides_in_and_what_is_looked_at_stays() {
    for grid in [false, true] {
        let tag = format!("new-{grid}");
        let (s, mut w) = downloads(&tag);
        if grid {
            let icons = w.app.control("Show as icons").unwrap();
            click(&mut w, icons);
        }
        let _on = Smooth::on();
        w.point((700.0, 650.0));
        let old = w.picture();
        made(&s.downloads(), "Just in.txt", 5, -1);
        w.app.show(&s.downloads());
        assert!(w.moving());
        let i = index(&w.app, "Just in.txt");
        assert_eq!(i, 0);
        let first = w.picture();
        // Everything is where it was, a hair on its way at most.
        assert!(w.app.item_node(0).is_some());
        let frames = w.settle();
        assert!((30..=45).contains(&frames), "{frames} frames of 4 ms");
        let last = w.picture();
        assert!(first != last && old != last);
        // Read again with nothing new: nothing moves.
        w.app.show(&s.downloads());
        assert!(!w.moving());

        // Scrolled: the same rows stay under the eye, at once.
        w.point((700.0, 400.0));
        w.wheel(200.0);
        w.settle();
        let built: Vec<usize> = (0..16).filter(|&i| w.app.item_node(i).is_some()).collect();
        let seen = built[built.len() / 2];
        let name = w.app.item_name(seen).unwrap();
        let at = rect(&w, w.app.item_node(seen).unwrap());
        made(&s.downloads(), "Another.txt", 5, -1);
        made(&s.downloads(), "Third.txt", 5, -1);
        w.app.show(&s.downloads());
        let seen = index(&w.app, &name);
        let now = rect(&w, w.app.item_node(seen).unwrap());
        assert_eq!(now.y, at.y, "grid {grid}");
        assert!(!w.moving());
    }
}

/// Scrolling builds no window again: the bar's buttons are the same, and so are the
/// rows and headings that stay.
#[test]
fn scrolling_keeps_the_headings_and_is_still_at_rest() {
    let _on = Smooth::on();
    let s = Scratch::new("in-place");
    std::fs::create_dir_all(s.downloads()).unwrap();
    for i in 0..400 {
        made(&s.downloads(), &format!("Made up {i}.txt"), 5, i / 7);
    }
    for grid in [false, true] {
        let mut w = window(&s, &s.downloads(), SIZE, 1.0);
        if grid && let Some(icons) = w.app.control("Show as icons") {
            click(&mut w, icons);
        }
        w.point((700.0, 400.0));
        for by in [55.0, 55.0, 110.0, 400.0, -200.0, 5000.0, -3000.0] {
            let bar = w.app.control("Details").unwrap();
            let before: Vec<_> = (0..12).map(|g| w.app.heading_nodes(g)).collect();
            w.wheel(by);
            while w.moving() {
                w.frame(ms(4));
                // The top always has the heading of what is under it.
                let first = w.app.top_index();
                assert!(first < 400);
            }
            for (g, was) in before.into_iter().enumerate() {
                if let (Some(was), Some(is)) = (was, w.app.heading_nodes(g)) {
                    assert_eq!(was, is, "heading {g} stays");
                }
            }
            assert_eq!(w.app.control("Details"), Some(bar));
            assert!(w.app.ui.layout_issues().is_empty());
            let there = w.picture();
            w.app.rebuild();
            w.app.ui.point_again();
            assert!(w.picture() == there, "{by}: as built whole");
        }
        assert!(!w.moving());
    }
}

fn golden(name: &str, w: &mut Window<FilesApp>) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    let pixels = w.picture();
    if std::env::var_os("SASH_UI_BLESS").is_some() {
        save(&path, &pixels, w.size);
        return;
    }
    let file = std::fs::File::open(&path).expect("golden missing (SASH_UI_BLESS=1 writes it)");
    let mut reader = png::Decoder::new(std::io::BufReader::new(file))
        .read_info()
        .unwrap();
    let mut data = vec![0; reader.output_buffer_size().unwrap()];
    let info = reader.next_frame(&mut data).unwrap();
    assert_eq!((info.width, info.height), w.size, "{name}");
    let off = |(a, b): (&[u8], &[u8])| a.iter().zip(b).any(|(x, y)| x.abs_diff(*y) > 8);
    let off = pixels.chunks(4).zip(data.chunks(4)).filter(|p| off(*p));
    let off = off.count();
    assert!(
        off <= pixels.len() / 4 / 1000,
        "{name}: {off} pixels differ"
    );
}

fn save(path: &Path, pixels: &[u8], (w, h): (u32, u32)) {
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut encoder = png::Encoder::new(file, w, h);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder.write_header().unwrap();
    writer.write_image_data(pixels).unwrap();
}

fn icons(w: &mut Window<FilesApp>) {
    if let Some(b) = w.app.control("Show as icons") {
        click(w, b);
    }
}

fn light(w: &mut Window<FilesApp>) {
    w.app.set_value_for_tests("appearance", "light");
    w.app.rebuild();
}

/// The pointer over heading `group`, and what comes with it there.
fn over(w: &mut Window<FilesApp>, group: usize) {
    let r = rect(w, w.app.heading_nodes(group).unwrap().0);
    w.point((f64::from(r.x) + 300.0, f64::from(r.y) + 17.0));
    w.settle();
}

#[test]
fn goldens_of_the_groups() {
    let _on = Smooth::on();
    for scale in [1.0, 1.5, 2.0] {
        for dark in [true, false] {
            let s = Scratch::new("goldens");
            std::fs::create_dir_all(s.downloads()).unwrap();
            for (name, size, days) in FILES {
                made(&s.downloads(), name, *size, *days);
            }
            let tone = if dark { "dark" } else { "light" };
            let mut w = window(&s, &s.downloads(), (720, 500), scale);
            if !dark {
                light(&mut w);
            }
            let end = format!("{tone}-x{scale}");
            // One folded, one pointed at.
            let (head, _) = w.app.heading_nodes(1).unwrap();
            click(&mut w, head);
            over(&mut w, 2);
            golden(&format!("groups-list-{end}"), &mut w);
            icons(&mut w);
            w.point((500.0, 300.0));
            w.wheel(150.0);
            w.settle();
            golden(&format!("groups-icons-{end}"), &mut w);
        }
    }
}

/// Pictures for the owner, of made-up files (see the top of this file).
#[test]
#[ignore = "writes pictures"]
fn pictures() {
    let Some(out) = std::env::var_os("SASH_GROUPS_PICTURES").map(PathBuf::from) else {
        return;
    };
    let _on = Smooth::on();
    let s = Scratch::new("pictures");
    std::fs::create_dir_all(s.downloads()).unwrap();
    for (name, size, days) in FILES {
        made(&s.downloads(), name, *size, *days);
    }
    let inside = s.downloads().join("Holiday photos");
    made(&inside, "Lease of the boat.pdf", 5000, 1);
    made(&inside, "Boat.jpg", 5000, 1);
    made(&s.downloads(), "Holiday photos", 0, 1);
    let shot = |name: &str, w: &mut Window<FilesApp>| {
        let pixels = w.picture();
        save(&out.join(format!("{name}.png")), &pixels, w.size);
    };
    let fresh = |size: (i32, i32), dark: bool| {
        let _ = std::fs::remove_dir_all(s.0.join("state"));
        let mut w = window(&s, &s.downloads(), size, 1.0);
        w.app = w.app.with_loader(IconLoader::system_with(None));
        if !dark {
            light(&mut w);
        }
        w.app.rebuild();
        w
    };
    for dark in [true, false] {
        let tone = if dark { "dark" } else { "light" };
        for grid in [false, true] {
            let view = if grid { "icons" } else { "list" };
            for (by, word) in [
                (SortBy::Modified, "date"),
                (SortBy::Name, "name"),
                (SortBy::Kind, "kind"),
                (SortBy::Size, "size"),
            ] {
                let mut w = fresh(SIZE, dark);
                if grid {
                    icons(&mut w);
                }
                sort(&mut w, by);
                w.point((900.0, 690.0));
                shot(&format!("after-{view}-{word}-{tone}"), &mut w);
            }
            let mut w = fresh((900, 500), dark);
            if grid {
                icons(&mut w);
            }
            over(&mut w, 0);
            shot(&format!("after-pointed-at-{view}-{tone}"), &mut w);
            let (_, all) = w.app.heading_nodes(0).unwrap();
            click(&mut w, all);
            shot(&format!("after-selected-{view}-{tone}"), &mut w);
            let (head, _) = w.app.heading_nodes(0).unwrap();
            click(&mut w, head);
            w.point((600.0, 490.0));
            shot(&format!("after-folded-{view}-{tone}"), &mut w);
            // Half way in a glide, the next heading pushing the one at the top.
            let mut w = fresh((900, 500), dark);
            if grid {
                icons(&mut w);
            }
            w.point((600.0, 300.0));
            let end = if grid { 175.0 } else { 105.0 };
            w.wheel(end / 2.0);
            w.settle();
            shot(&format!("after-stays-{view}-{tone}"), &mut w);
            w.wheel(end / 2.0 + if grid { 34.0 } else { 13.0 });
            for _ in 0..9 {
                w.frame(ms(4));
            }
            assert!(w.moving());
            shot(&format!("after-pushed-in-a-glide-{view}-{tone}"), &mut w);
        }
        let mut w = fresh((506, 500), dark);
        w.point((300.0, 490.0));
        shot(&format!("after-narrow-{tone}"), &mut w);
        let mut w = fresh((900, 400), dark);
        w.app.search_for("lease");
        w.settle();
        shot(&format!("after-search-{tone}"), &mut w);
    }
    let one = s.home().join("One group");
    std::fs::create_dir_all(&one).unwrap();
    for (name, size, _) in &FILES[..3] {
        made(&one, name, *size, 0);
    }
    let mut w = window(&s, &one, (900, 400), 1.0);
    w.app = w.app.with_loader(IconLoader::system_with(None));
    w.app.rebuild();
    shot("after-one-group", &mut w);
    let trash = s.home().join(".local/share/Trash");
    std::fs::create_dir_all(trash.join("info")).unwrap();
    std::fs::create_dir_all(trash.join("files")).unwrap();
    for (i, (name, size, days)) in FILES.iter().take(8).enumerate() {
        made(&trash.join("files"), name, *size, days + 400);
        let when = NOW - [0, 0, 1, 3, 3, 9, 40, 700][i] * DAY;
        let text = sash_files::ops::info_text(&s.home().join(name), when);
        std::fs::write(trash.join("info").join(format!("{name}.trashinfo")), text).unwrap();
    }
    let mut w = window(&s, &trash.join("files"), (900, 560), 1.0);
    w.app = w.app.with_loader(IconLoader::system_with(None));
    if let Some(b) = w.app.control("Show as a list") {
        click(&mut w, b);
    }
    sort(&mut w, SortBy::Modified);
    shot("after-trash", &mut w);
}
