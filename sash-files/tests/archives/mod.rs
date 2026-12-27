// SPDX-License-Identifier: Apache-2.0

//! Archives in Files' window (design 88): the menus' rows, the dialogs, the pill and
//! the notification. The archives' own rules are tested in src/archive/tests.rs.

use sash_files::{
    archive,
    choose::Answer,
    io::{Finished, Io, Job, OpReply},
    notices::{Board, Say},
    ops::Error,
    pack::Pack,
};

use super::*;

#[path = "../../src/archive/tests/make.rs"]
mod make;

use make::{E, file, gz_of, tar_of, zip_of};

const T: Duration = Duration::from_secs(1);

/// The app with made-up archives in Documents.
fn with_archives(s: &Scratch, home: &Path, archives: &[(&str, Vec<u8>)]) -> FilesApp {
    for (name, bytes) in archives {
        write(&home.join("Documents").join(name), bytes);
    }
    let mut app = app_with_apps(s, home);
    app.set_value_for_tests("effects.animations", "off");
    app
}

fn scans() -> Vec<u8> {
    zip_of(&[file("Page 1.txt", "one"), file("Page 2.txt", "two")])
}

/// What the window says, on one line.
fn words(app: &FilesApp) -> String {
    says(&app.ui).join(" ")
}

fn key(app: &mut FilesApp, key: Key) {
    send(app, Input::Key(key), T);
}

fn press(app: &mut FilesApp, name: &str) {
    let node = app
        .control(name)
        .unwrap_or_else(|| panic!("a control {name}"));
    click(app, node, T);
}

/// The last control of this name: a dialog's button is named like its title.
fn press_last(app: &mut FilesApp, name: &str) {
    let node = last(app, name);
    click(app, node, T);
}

fn last(app: &FilesApp, name: &str) -> sash_ui::tree::NodeId {
    let all = app.ui.semantics();
    let is = |t: &sash_ui::Text| matches!(t, sash_ui::Text::Own(o) if o == name);
    let tree = app.ui.tree();
    let label = |id| tree.get(id).is_some_and(|n| n.label_text().is_some());
    let found = all.iter().rfind(|s| !label(s.id) && s.name.is_some_and(is));
    found.unwrap_or_else(|| panic!("a control {name}")).id
}

fn dimmed(app: &FilesApp, name: &str) -> bool {
    app.ui.tree().is_disabled(last(app, name))
}

fn double_click(app: &mut FilesApp, name: &str) {
    for ms in [0, 100] {
        let node = app.item_node(index_of(app, name)).expect("it shows");
        click(app, node, T + Duration::from_millis(ms));
    }
}

fn password_is_nowhere(app: &FilesApp, password: &str) {
    assert!(!words(app).contains(password));
}

#[test]
fn the_rows_of_an_archive() {
    let s = Scratch::new("arc-rows");
    let home = home(&s.0);
    let mut app = with_archives(&s, &home, &[("Scans 2025.zip", scans())]);
    choose(&mut app, &["Scans 2025.zip"]);
    let rows = app.menu_labels(MenuKind::Items);
    assert_eq!(
        rows,
        [
            ("Extract here", true),
            ("Extract to", true),
            ("Open with", true),
            ("Cut", true),
            ("Copy", true),
            ("Rename", true),
            ("Compress", true),
            ("Move to Trash", true),
            ("Properties", true)
        ]
    );
    let places = says(&app.places_menu_for_tests());
    assert_eq!(places, ["Home", "Downloads", "Pictures", "Choose a folder"]);
    // With something else beside it, it is a file as any other.
    choose(&mut app, &["Scans 2025.zip", "Notes.txt"]);
    let rows = app.menu_labels(MenuKind::Items);
    assert!(rows.iter().all(|r| r.0 != "Extract here"));
    // Where nothing may be written: elsewhere only.
    use std::os::unix::fs::PermissionsExt;
    let mode = |m| {
        let m = std::fs::Permissions::from_mode(m);
        std::fs::set_permissions(home.join("Documents"), m).unwrap();
    };
    mode(0o555);
    choose(&mut app, &["Scans 2025.zip"]);
    let rows = app.menu_labels(MenuKind::Items);
    mode(0o755);
    for (row, can) in [
        ("Extract here", false),
        ("Extract to", true),
        ("Compress", false),
    ] {
        assert!(rows.contains(&(row, can)), "{row}");
    }
}

/// The same for the gzip kinds, and an app is only used when it is asked for.
#[test]
fn a_double_click_extracts_a_gzip() {
    let two = [file("Page 1.txt", "one"), file("Page 2.txt", "two")];
    let tar = gz_of(&tar_of(&two));
    for (name, bytes, made, inside) in [
        ("Pages.tar.gz", tar.clone(), "Pages/Page 1.txt", "one"),
        ("More.tgz", tar, "More/Page 2.txt", "two"),
        (
            "Letter.txt.gz",
            gz_of(b"Dear all"),
            "Letter.txt",
            "Dear all",
        ),
    ] {
        let s = Scratch::new("arc-gzip");
        let home = home(&s.0);
        let docs = home.join("Documents");
        let mut app = with_archives(&s, &home, &[(name, bytes)]);
        choose(&mut app, &[name]);
        let rows = app.menu_labels(MenuKind::Items);
        for row in ["Extract here", "Extract to", "Open with"] {
            assert!(rows.contains(&(row, true)), "{name}: {row}");
        }
        double_click(&mut app, name);
        assert!(app.opened.is_empty(), "no app");
        assert_eq!(text_of(&docs.join(made)), inside);
        assert!(docs.join(name).exists());
    }
    // Compress does not offer it.
    assert!(Pack::ALL.iter().all(|k| !k.suffix().contains("gz")));
}

/// A double click takes it apart: the new folder is selected, the archive stays, Undo
/// takes the folder away again.
#[test]
fn a_double_click_extracts() {
    let s = Scratch::new("arc-double");
    let home = home(&s.0);
    let docs = home.join("Documents");
    let mut app = with_archives(&s, &home, &[("Scans 2025.zip", scans())]);
    double_click(&mut app, "Scans 2025.zip");
    assert!(app.opened.is_empty(), "no app");
    assert_eq!(text_of(&docs.join("Scans 2025/Page 1.txt")), "one");
    assert!(docs.join("Scans 2025.zip").exists());
    let new = index_of(&app, "Scans 2025");
    assert_eq!(app.selected.iter().copied().collect::<Vec<_>>(), [new]);
    assert!(words(&app).contains("Extracted Scans 2025.zip"));
    press(&mut app, "Undo");
    assert!(!docs.join("Scans 2025").exists());
    assert!(docs.join("Scans 2025.zip").exists());
    // Enter, and another folder.
    choose(&mut app, &["Scans 2025.zip"]);
    key(&mut app, Key::Enter);
    assert!(docs.join("Scans 2025").is_dir());
    choose(&mut app, &["Scans 2025.zip"]);
    app.extract_to_for_tests(&home.join("Downloads"));
    assert!(home.join("Downloads/Scans 2025").is_dir());
    // An app that is named gets the file.
    choose(&mut app, &["Scans 2025.zip"]);
    app.open_with_for_tests("viewer.desktop");
    assert_eq!(app.opened.len(), 1);
}

/// What was left out is said.
#[test]
fn what_is_left_out_is_said() {
    let s = Scratch::new("arc-left");
    let home = home(&s.0);
    let tar = tar_of(&[
        file("a", "a"),
        file("b", "b"),
        make::link("out", "/etc/passwd"),
        E::Odd(b"pipe".to_vec(), 0o010644),
    ]);
    let mut app = with_archives(&s, &home, &[("Things.tar", tar)]);
    double_click(&mut app, "Things.tar");
    let said = words(&app);
    assert!(
        said.contains("Extracted Things.tar, 2 items left out"),
        "{said}"
    );
}

/// "Choose a folder": only a local folder that is there is taken.
#[test]
fn a_chosen_folder() {
    let s = Scratch::new("arc-choose");
    let home = home(&s.0);
    let mut app = with_archives(&s, &home, &[("Scans 2025.zip", scans())]);
    let archive = vec![home.join("Documents/Scans 2025.zip")];
    for uris in [
        vec!["https://example.org/".to_owned()],
        vec!["file:///not/there".to_owned()],
        Vec::new(),
    ] {
        app.folder_chosen(archive.clone(), Answer::Uris(uris));
    }
    app.folder_chosen(archive.clone(), Answer::Cancelled);
    assert_eq!(std::fs::read_dir(home.join("Pictures")).unwrap().count(), 0);
    let to = format!("file://{}", home.join("Pictures").display());
    app.folder_chosen(archive.clone(), Answer::Uris(vec![to]));
    assert!(home.join("Pictures/Scans 2025/Page 2.txt").exists());
    app.folder_chosen(archive, Answer::NoPortal);
    assert!(words(&app).contains("The file dialog could not be shown"));
}

#[test]
fn compress_asks_for_a_name() {
    let s = Scratch::new("arc-compress");
    let home = home(&s.0);
    let docs = home.join("Documents");
    let mut app = with_archives(&s, &home, &[("Taken.zip", scans())]);
    choose(&mut app, &["Notes.txt"]);
    app.menu_choose(MenuKind::Items, "Compress");
    assert!(app.asking());
    let said = words(&app);
    assert!(said.contains("Notes.txt, 2 KB"), "{said}");
    // The name is filled in: Enter is enough.
    key(&mut app, Key::Enter);
    assert!(!app.asking());
    assert!(docs.join("Notes.zip").exists());
    assert!(words(&app).contains("Made Notes.zip"), "{}", words(&app));
    // The next one has a name of its own.
    choose(&mut app, &["Notes.txt"]);
    app.menu_choose(MenuKind::Items, "Compress");
    let field = app.control("Name of the archive").unwrap();
    assert_eq!(app.ui.field_text(field), Some("Notes 2"));
    assert_eq!(app.ui.focused(), Some(field));
    // A name that is there, and one that cannot be.
    send(&mut app, Input::Text("Taken".into()), T);
    assert!(words(&app).contains("There is already one with that name here."));
    assert!(dimmed(&app, "Compress"));
    key(&mut app, Key::Enter);
    assert!(app.asking(), "nothing is replaced");
    send(&mut app, Input::Text("/x".into()), T);
    assert!(words(&app).contains("That name cannot be used."));
    // Another kind has another name on the disk.
    app.menu_choose(MenuKind::Pack, ".tar.xz");
    let kind = app.control("Kind of archive").unwrap();
    let kind = app.ui.tree().get(kind).unwrap();
    let shown = kind.access_details().and_then(|a| a.value.clone());
    assert!(matches!(shown, Some(sash_ui::Text::Own(v)) if v == ".tar.xz"));
    assert!(dimmed(&app, "Lock with a password"));
    send(&mut app, Input::Shortcut('a'), T);
    send(&mut app, Input::Text("Taken".into()), T);
    assert!(!dimmed(&app, "Compress"));
    press_last(&mut app, "Compress");
    assert!(docs.join("Taken.tar.xz").exists());
    // Escape makes nothing, and what is under the dialog is not to be reached.
    let before = std::fs::read_dir(&docs).unwrap().count();
    choose(&mut app, &["Notes.txt"]);
    app.menu_choose(MenuKind::Items, "Compress");
    send(&mut app, Input::Shortcut('c'), T);
    double_click(&mut app, "Invoices");
    assert!(folder_of(&app).ends_with("Documents"));
    key(&mut app, Key::Escape);
    assert!(!app.asking());
    assert_eq!(std::fs::read_dir(&docs).unwrap().count(), before);
}

/// Locked with a password, opened with a wrong one and then the right one.
#[test]
fn a_lock_and_its_password() {
    for kind in [Pack::Zip, Pack::SevenZip] {
        let s = Scratch::new(&format!("arc-lock{}", kind.suffix()));
        let home = home(&s.0);
        let docs = home.join("Documents");
        let mut app = with_archives(&s, &home, &[]);
        choose(&mut app, &["Notes.txt"]);
        app.menu_choose(MenuKind::Items, "Compress");
        app.menu_choose(MenuKind::Pack, kind.suffix());
        press_last(&mut app, "Lock with a password");
        let said = words(&app);
        assert!(said.contains("nobody can open the archive"), "{said}");
        assert!(dimmed(&app, "Compress"), "a lock needs a password");
        send(&mut app, Input::Text("hunter2 ".into()), T);
        password_is_nowhere(&app, "hunter2");
        press(&mut app, "Show password");
        let field = app.control("Password").unwrap();
        assert_eq!(app.ui.field_text(field), Some("hunter2 "), "kept as typed");
        press_last(&mut app, "Compress");
        password_is_nowhere(&app, "hunter2");
        std::fs::remove_file(docs.join("Notes.txt")).unwrap();
        app.reload();

        let name = format!("Notes{}", kind.suffix());
        double_click(&mut app, &name);
        assert!(app.asking());
        let said = words(&app);
        assert!(said.contains(&format!("{name} is locked")), "{said}");
        assert!(said.contains("Nothing is written until the password is right."));
        assert!(!docs.join("Notes.txt").exists());
        assert!(dimmed(&app, "Extract"));
        send(&mut app, Input::Text("wrong".into()), T);
        key(&mut app, Key::Enter);
        assert!(words(&app).contains("That password didn’t work. Try again."));
        let field = app.control("Password").unwrap();
        assert_eq!(app.ui.field_text(field), Some(""), "emptied");
        assert_eq!(app.ui.focused(), Some(field));
        assert!(dimmed(&app, "Extract"));
        assert!(!docs.join("Notes.txt").exists());
        send(&mut app, Input::Text("hunter2 ".into()), T);
        press(&mut app, "Extract");
        assert!(!app.asking());
        assert!(docs.join("Notes.txt").exists());
        password_is_nowhere(&app, "hunter2");
        // Cancel leaves everything as it is.
        std::fs::remove_file(docs.join("Notes.txt")).unwrap();
        app.reload();
        double_click(&mut app, &name);
        press(&mut app, "Cancel");
        assert!(!app.asking() && !docs.join("Notes.txt").exists());
    }
}

/// What cannot be opened is said in a dialog, and nothing is left behind.
#[test]
fn an_archive_that_cannot_be_opened() {
    let s = Scratch::new("arc-broken");
    let home = home(&s.0);
    let docs = home.join("Documents");
    let short = scans();
    let mut app = with_archives(
        &s,
        &home,
        &[
            ("Short.zip", short[..short.len() / 2].to_vec()),
            ("Evil.zip", zip_of(&[file("../out", "x")])),
            ("Junk.7z", vec![b'x'; 400]),
        ],
    );
    let before = std::fs::read_dir(&docs).unwrap().count();
    double_click(&mut app, "Short.zip");
    let said = words(&app);
    assert!(said.contains("This archive is damaged"), "{said}");
    assert!(said.contains("Short.zip ends too early. What was written"));
    assert!(!said.contains("Extracted"), "no pill besides");
    press(&mut app, "OK");
    assert!(!app.asking());
    double_click(&mut app, "Evil.zip");
    assert!(words(&app).contains("This archive is not safe"));
    key(&mut app, Key::Enter);
    double_click(&mut app, "Junk.7z");
    assert!(words(&app).contains("This archive is damaged"));
    key(&mut app, Key::Escape);
    assert!(!app.asking());
    assert_eq!(std::fs::read_dir(&docs).unwrap().count(), before);
    // Two at once are asked one after the other.
    choose(&mut app, &["Short.zip", "Evil.zip"]);
    app.menu_choose(MenuKind::Items, "Open");
    key(&mut app, Key::Escape);
    assert!(app.asking());
    key(&mut app, Key::Escape);
    assert!(!app.asking());
    // No room, for both.
    for (job, said) in [
        (
            extract_job(&docs),
            "What is in Scans 2025.zip does not fit here.",
        ),
        (compress_job(&docs), "New.zip does not fit here."),
    ] {
        app.finished(finished(job, Vec::new(), Some(Error::NoSpace)));
        let all = words(&app);
        assert!(
            all.contains("There is not enough space") && all.contains(said),
            "{all}"
        );
        key(&mut app, Key::Enter);
    }
}

fn extract_job(docs: &Path) -> Job {
    Job::Extract {
        archive: docs.join("Scans 2025.zip"),
        dest: docs.to_path_buf(),
        password: None,
    }
}

fn compress_job(docs: &Path) -> Job {
    Job::Compress {
        sources: vec![docs.join("Notes.txt")],
        dest: docs.to_path_buf(),
        name: "New.zip".into(),
        kind: Pack::Zip,
        password: None,
    }
}

fn finished(job: Job, made: Vec<PathBuf>, error: Option<Error>) -> Finished {
    Finished {
        job,
        done: None,
        made,
        error,
        left_out: 0,
    }
}

struct List(std::rc::Rc<std::cell::RefCell<Vec<Say>>>);

impl Board for List {
    fn say(&mut self, say: Say) {
        self.0.borrow_mut().push(say);
    }
}

/// Behind another window: a notification with how far it is, and at its end the button
/// that shows what came out. Nothing that is printed for debugging holds a name.
#[test]
fn an_archive_nobody_looks_at_is_a_notification() {
    let said = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
    let s = Scratch::new("arc-notices");
    let home = home(&s.0);
    let docs = home.join("Documents");
    let mut app = with_archives(&s, &home, &[]).with_board(Box::new(List(said.clone())));
    app.work_for_tests(
        "Extracting Scans 2025.zip",
        (0, 1),
        (62_000_000, 148_000_000),
    );
    app.set_front(false);
    let work = Say::Work {
        text: "Extracting Scans 2025.zip".into(),
        count: "62 of 148 MB".into(),
        percent: 41,
    };
    assert_eq!(said.borrow()[..], [work]);
    let made = docs.join("Invoices");
    app.finished(finished(extract_job(&docs), vec![made.clone()], None));
    let done = Say::Done {
        text: "Extracted Scans 2025.zip".into(),
        made: Some(made),
    };
    assert_eq!(said.borrow().last(), Some(&done));
    let all = format!("{:?} {:?}", said.borrow(), app.message());
    assert!(!all.contains("Scans"), "{all}");
    assert!(!format!("{:?}", extract_job(&docs)).contains("Scans"));
}

/// On Files' own thread, which the shell's desktop has no archives on.
#[test]
fn the_thread_takes_archives_apart_and_can_be_stopped() {
    let s = Scratch::new("arc-thread");
    let end = |io: &Io| {
        for _ in 0..1000 {
            for reply in io.op_replies() {
                if let OpReply::Finished(f) = reply {
                    return f;
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("the job never ended");
    };
    let archive = s.0.join("a.zip");
    write(&archive, &scans());
    let job = Job::Extract {
        archive,
        dest: s.0.clone(),
        password: None,
    };
    let roots = sash_files::ops::Roots {
        home_trash: s.0.join("trash"),
        uid: 0,
    };
    let desktop = Io::start(|_| {}, None);
    desktop.job(job.clone(), roots.clone());
    assert!(end(&desktop).error.is_some());
    assert!(!s.0.join("a").exists());
    let files = Io::start(|_| {}, Some(archive::run));
    files.job(job, roots);
    let f = end(&files);
    assert_eq!((f.error, f.made), (None, vec![s.0.join("a")]));
}

/// The dialogs at every state, in a window of any size.
fn dialogs(s: &Scratch, home: &Path, light: bool) -> Vec<(&'static str, FilesApp)> {
    let locked = make::old_lock(b"pw", b"secret");
    let mut out = Vec::new();
    for name in [
        "compress", "taken", "lock", "xz", "locked", "wrong", "damaged",
    ] {
        let short = scans();
        let mut app = with_archives(
            s,
            home,
            &[
                ("Tax papers.zip", locked.clone()),
                ("Scans 2025.zip", short[..short.len() / 2].to_vec()),
            ],
        );
        if light {
            app.set_value_for_tests("appearance", "light");
        }
        match name {
            "locked" | "wrong" => {
                double_click(&mut app, "Tax papers.zip");
                if name == "wrong" {
                    send(&mut app, Input::Text("no".into()), T);
                    key(&mut app, Key::Enter);
                } else {
                    send(&mut app, Input::Text("password".into()), T);
                }
            }
            "damaged" => double_click(&mut app, "Scans 2025.zip"),
            _ => {
                choose(&mut app, &["Budget 2026.ods"]);
                app.menu_choose(MenuKind::Items, "Compress");
            }
        }
        match name {
            "taken" => send(&mut app, Input::Text("Tax papers".into()), T),
            "xz" => app.menu_choose(MenuKind::Pack, ".tar.xz"),
            "lock" => {
                press_last(&mut app, "Lock with a password");
                send(&mut app, Input::Text("password".into()), T);
            }
            _ => {}
        }
        assert!(app.asking(), "{name}");
        out.push((name, app));
    }
    out
}

#[test]
fn the_dialogs_fit_any_window_and_are_named() {
    let s = Scratch::new("arc-fits");
    let home = home(&s.0);
    for (name, mut app) in dialogs(&s, &home, false) {
        assert!(app.ui.issues().is_empty(), "{name}: {:?}", app.ui.issues());
        for (w, h) in [(1500, 947), (900, 300), (640, 400), (506, 340)] {
            app.set_size((w, h));
            check_fits(&mut app.ui, &format!("{name} at {w}x{h}"), true);
            // The keyboard never leaves the dialog.
            let inside = app.ui.focused().and_then(|f| app.ui.tree().get(f));
            assert!(inside.is_some(), "{name}");
        }
    }
}

/// A dialog leaves the bar as it is (docs/design.md, "Every app alike"): the window can
/// still be moved and closed.
#[test]
fn the_dialogs_leave_the_bar() {
    let s = Scratch::new("arc-bar");
    let home = home(&s.0);
    for (name, mut app) in dialogs(&s, &home, false) {
        app.set_size((900, 560));
        app.set_bar(sash_ui::window_bar::Place {
            buttons: Some(102),
            focused: true,
        });
        let look = |app: &mut FilesApp| {
            let (pixels, w, _) = draw_scaled(&mut app.ui, 1.0);
            pixels[..(w * 34 * 4) as usize].to_vec()
        };
        let (items, bar) = (app.bar_items().to_vec(), look(&mut app));
        assert!(!items.is_empty(), "{name}");
        key(&mut app, Key::Escape);
        assert!(!app.asking(), "{name}");
        assert_eq!(app.bar_items(), items, "{name}: the free part still drags");
        assert!(look(&mut app) == bar, "{name}: nothing is drawn on it");
    }
}

#[test]
fn goldens_of_the_archives() {
    let s = Scratch::new("arc-goldens");
    let home = home(&s.0);
    for light in [false, true] {
        let mode = if light { "light" } else { "dark" };
        for (name, mut app) in dialogs(&s, &home, light) {
            let size = (900, 560);
            app.set_size(size);
            thumbnails(&mut app);
            for (scale, tag) in [(1.0, "x1"), (1.5, "x1_5"), (2.0, "x2")] {
                if scale != 1.0 && !matches!(name, "lock" | "wrong") {
                    continue;
                }
                app.set_scale(scale);
                thumbnails(&mut app);
                let (pixels, w, h) = draw_scaled(&mut app.ui, scale);
                golden(&format!("files-ask-{name}-{mode}-{tag}"), &pixels, w, h);
            }
            if name == "damaged" {
                app.set_scale(1.0);
                app.set_size((506, 220));
                let (pixels, w, h) = draw_scaled(&mut app.ui, 1.0);
                golden(&format!("files-ask-short-{mode}-x1"), &pixels, w, h);
                key(&mut app, Key::Escape);
                app.set_size(size);
                app.work_for_tests(
                    "Extracting Scans 2025.zip",
                    (0, 1),
                    (62_000_000, 148_000_000),
                );
                let (pixels, w, h) = draw_scaled(&mut app.ui, 1.0);
                golden(&format!("files-ask-pill-{mode}-x1"), &pixels, w, h);
            }
            if name == "taken" {
                for (scale, tag) in [(1.0, "x1"), (1.5, "x1_5"), (2.0, "x2")] {
                    let mut kinds = app.menu_for_tests(MenuKind::Pack, false, "");
                    let (pixels, w, h) = draw_scaled(&mut kinds, scale);
                    golden(&format!("files-menu-kinds-{mode}-{tag}"), &pixels, w, h);
                }
                key(&mut app, Key::Escape);
                choose(&mut app, &["Scans 2025.zip"]);
                let (pixels, w, h) = draw_scaled(&mut app.ui, 1.0);
                golden(&format!("files-archives-{mode}-x1"), &pixels, w, h);
                for (scale, tag) in [(1.0, "x1"), (1.5, "x1_5"), (2.0, "x2")] {
                    for (what, mut ui) in [
                        ("archive", app.menu_for_tests(MenuKind::Items, false, "")),
                        ("places", app.places_menu_for_tests()),
                    ] {
                        let (pixels, w, h) = draw_scaled(&mut ui, scale);
                        golden(&format!("files-menu-{what}-{mode}-{tag}"), &pixels, w, h);
                    }
                }
            }
        }
    }
}
