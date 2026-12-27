// SPDX-License-Identifier: Apache-2.0

//! The Text Editor's window as drawn and driven (CPU, no compositor): goldens of a
//! Markdown file with three tabs, the sidebar and the minimap, and of a TOML file with
//! the find bar and a colour swatch (dark and light, scales 1, 1.5 and 2;
//! SASH_UI_BLESS=1 writes them, each looked at before it is kept), every control
//! named, typing and saving through the window, the unsaved question for one tab and
//! for a window of tabs, find and replace, the folder tree and the outline, and the
//! wheel going where the pointer is, and that the library prints nothing (no file
//! name or text can reach stderr). Files live under the temporary directory only.

use std::path::PathBuf;

use sash_text_editor::app::{EditorApp, MIN_WINDOW};
use sash_ui::app::WindowLook;

const SIZE: (i32, i32) = (1100, 700);

const MARKDOWN: &str = "# Shell notes

Notes for the **dock** and the launcher, kept with the code.

## Tasks

- [x] Pin apps to the dock
- [ ] Recent files in the launcher
- [ ] Read `effects.glass` from Settings
1. See [the design](https://example.org/design)

```toml
[dock]
position = \"bottom\" # or left, right
size = 55
autohide = false
```

> Quoted text stays plain.
\tA tab is four cells.
";

const TOML: &str = "# Settings for the dock
[dock]
position = \"bottom\"
size = 55
pinned = [\"files\", \"text-editor\", \"settings\"]

accent = \"#5EC4BE\"

[launcher]
recent = 4
when = 1979-05-27T07:32:00Z
";

struct Scratch(PathBuf);

impl Scratch {
    fn new(tag: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "sash-text-editor-window-{tag}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn golden(name: &str, pixels: &[u8], w: u32, h: u32) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/golden")
        .join(format!("{name}.png"));
    if std::env::var_os("SASH_UI_BLESS").is_some() {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let file = std::fs::File::create(&path).expect("golden file");
        let mut encoder = png::Encoder::new(std::io::BufWriter::new(file), w, h);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .expect("png header")
            .write_image_data(pixels)
            .expect("png data");
        return;
    }
    let decoder = png::Decoder::new(std::io::BufReader::new(
        std::fs::File::open(&path).expect("golden missing (SASH_UI_BLESS=1 writes it)"),
    ));
    let mut reader = decoder.read_info().expect("png");
    let mut data = vec![0; reader.output_buffer_size().expect("png size")];
    let info = reader.next_frame(&mut data).expect("png frame");
    assert_eq!((info.width, info.height), (w, h), "{name}: size");
    let mut off = 0usize;
    let mut worst = 0u8;
    for (a, b) in pixels.chunks(4).zip(data.chunks(4)) {
        let d = a
            .iter()
            .zip(b)
            .map(|(x, y)| x.abs_diff(*y))
            .max()
            .unwrap_or(0);
        if d > 2 {
            off += 1;
        }
        worst = worst.max(d);
    }
    let limit = (w * h) as usize / 200;
    assert!(
        off <= limit && worst <= 32,
        "{name}: {off} pixels off (limit {limit}), worst {worst}"
    );
}

fn focused() -> WindowLook {
    WindowLook {
        maximized: false,
        fullscreen: false,
        focused: true,
        bar_buttons: None,
    }
}

/// An app with one window on `path` holding `text`.
fn window(scratch: &Scratch, name: &str, text: &str, scale: f32, light: bool) -> EditorApp {
    let path = scratch.0.join(name);
    std::fs::write(&path, text).unwrap();
    let mut app = EditorApp::new(Vec::new(), Some(scratch.0.clone()));
    if light {
        app.set_value_for_tests("appearance", "light");
    }
    app.window_for_tests(1, Some(path), text, SIZE, scale);
    app.look_for_tests(1, focused());
    app
}

/// The design's folder: notes, a folder of sketches, a TOML file and a list.
fn notes(scratch: &Scratch) -> PathBuf {
    let dir = scratch.0.join("sash-notes");
    std::fs::create_dir_all(dir.join("sketches")).unwrap();
    std::fs::write(dir.join("sketches/dock.md"), "# Dock\n").unwrap();
    std::fs::write(dir.join("shell.md"), MARKDOWN).unwrap();
    std::fs::write(dir.join("wm.md"), "# Window manager\n").unwrap();
    std::fs::write(dir.join("apps.md"), "# Apps\n").unwrap();
    std::fs::write(dir.join("sash.toml"), TOML).unwrap();
    std::fs::write(dir.join("todo.txt"), "milk\n").unwrap();
    std::fs::write(dir.join(".hidden"), "x").unwrap();
    dir
}

/// The design's window: shell.md shown, sash.toml and todo.txt in tabs beside it.
fn design_window(scratch: &Scratch, scale: f32, light: bool) -> EditorApp {
    let dir = notes(scratch);
    let mut app = EditorApp::new(Vec::new(), Some(scratch.0.clone()));
    if light {
        app.set_value_for_tests("appearance", "light");
    }
    app.window_for_tests(1, Some(dir.join("shell.md")), MARKDOWN, SIZE, scale);
    app.look_for_tests(1, focused());
    app.tab_for_tests(1, Some(dir.join("sash.toml")), TOML);
    app.tab_for_tests(1, Some(dir.join("todo.txt")), "milk\n");
    app.show_tab_for_tests(1, 0);
    app
}

#[test]
fn markdown_goldens() {
    let scratch = Scratch::new("md");
    for (scale, tag) in [(1.0, "x1"), (1.5, "x1_5"), (2.0, "x2")] {
        for light in [false, true] {
            if light && scale != 1.0 {
                continue;
            }
            let mut app = design_window(&scratch, scale, light);
            // The caret on line 7, a selection on line 3.
            app.with_doc_for_tests(1, |d| {
                d.set_caret(sash_text_editor::buffer::Pos::new(2, 10), false);
                d.set_caret(sash_text_editor::buffer::Pos::new(2, 18), true);
            });
            app.look_for_tests(1, bar(Some(102), true));
            let (w, h, px) = app.render_for_tests(1);
            let theme = if light { "light" } else { "dark" };
            golden(&format!("editor-markdown-{theme}-{tag}"), &px, w, h);
        }
    }
}

#[test]
fn toml_with_find_and_unsaved_goldens() {
    let scratch = Scratch::new("toml");
    for (scale, tag) in [(1.0, "x1"), (2.0, "x2")] {
        let mut app = window(&scratch, "dock.toml", TOML, scale, false);
        // Without the sidebar; the swatch on line 7.
        app.sidebar_for_tests(1, false);
        app.with_doc_for_tests(1, |d| {
            d.set_caret(sash_text_editor::buffer::Pos::new(3, 10), false);
            d.type_text("5");
        });
        app.find_for_tests(1, "dock", Some("panel"));
        let (w, h, px) = app.render_for_tests(1);
        golden(&format!("editor-toml-find-dark-{tag}"), &px, w, h);
    }
    // The smallest window: every button of the find bar in view.
    let mut app = window(&scratch, "dock.toml", TOML, 1.0, false);
    app.resize_for_tests(1, (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32));
    app.find_for_tests(1, "o", Some("panel"));
    let (w, h, px) = app.render_for_tests(1);
    golden("editor-find-420x300-dark-x1", &px, w, h);
}

#[test]
fn the_unsaved_question_golden() {
    let scratch = Scratch::new("ask");
    let mut app = window(&scratch, "notes.md", "# Notes\n", 1.0, false);
    app.with_doc_for_tests(1, |d| {
        d.doc_end(false);
        d.type_text("more");
    });
    app.ask_unsaved_for_tests(1);
    assert!(app.asking_for_tests(1));
    app.look_for_tests(1, bar(Some(102), true));
    let (w, h, px) = app.render_for_tests(1);
    golden("editor-unsaved-dark-x1", &px, w, h);
}

#[test]
fn every_control_is_named() {
    let scratch = Scratch::new("names");
    let mut app = window(&scratch, "dock.toml", TOML, 1.0, false);
    app.find_for_tests(1, "dock", Some("x"));
    assert_eq!(app.issues_for_tests(1), 0);
    app.ask_unsaved_for_tests(1);
    assert_eq!(app.issues_for_tests(1), 0);
}

#[test]
fn status_bar_and_find_count() {
    let scratch = Scratch::new("status");
    let mut app = window(&scratch, "dock.toml", TOML, 1.0, false);
    app.with_doc_for_tests(1, |d| {
        d.set_caret(sash_text_editor::buffer::Pos::new(2, 4), false)
    });
    let status = app.status_for_tests(1);
    assert_eq!(status[0], "Ln 3, Col 5");
    assert_eq!(status[1], "27 words");
    app.find_for_tests(1, "dock", None);
    let status = app.status_for_tests(1);
    // "Settings for the dock" and "[dock]", both before the caret: find wraps to the
    // first.
    assert_eq!(status.last().map(String::as_str), Some("1 of 2"));
    app.find_for_tests(1, "nothing here", None);
    assert_eq!(
        app.status_for_tests(1).last().map(String::as_str),
        Some("No results")
    );
}

#[test]
fn typing_saving_and_changes_on_disk() {
    let scratch = Scratch::new("save");
    let mut app = window(&scratch, "notes.md", "# Notes\r\nfirst\r\n", 1.0, false);
    assert!(!app.modified_for_tests(1));
    app.with_doc_for_tests(1, |d| {
        // The file's last line end is kept, not shown as an empty line (as vim).
        d.doc_end(false);
        d.newline();
        d.type_text("second");
    });
    assert!(app.modified_for_tests(1));
    assert!(app.save_for_tests(1));
    assert!(!app.modified_for_tests(1));
    // CRLF kept.
    let path = scratch.0.join("notes.md");
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "# Notes\r\nfirst\r\nsecond\r\n"
    );
    // Someone else writes the file: saving asks first.
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&path, "theirs\n").unwrap();
    app.with_doc_for_tests(1, |d| d.type_text("x"));
    assert!(!app.save_for_tests(1));
    assert!(app.asking_for_tests(1));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "theirs\n");
}

#[test]
fn replace_all_through_the_window_is_one_undo() {
    let scratch = Scratch::new("replace");
    let mut app = window(&scratch, "dock.toml", TOML, 1.0, false);
    app.find_for_tests(1, "dock", Some("panel"));
    app.with_doc_for_tests(1, |d| {
        let ranges = sash_text_editor::find::matches(&d.buf, "dock");
        d.replace_all(&ranges, "panel");
    });
    assert!(!app.text_for_tests(1).contains("dock"));
    app.with_doc_for_tests(1, |d| d.undo());
    assert_eq!(app.text_for_tests(1), TOML);
}

/// A file opened at a line and a column (the Terminal's paths): the caret is there and in
/// view, in a tab that was open too; past the end it is at the end.
#[test]
fn a_file_opens_at_a_line() {
    let scratch = Scratch::new("at");
    let mut app = design_window(&scratch, 1.0, false);
    let path = scratch.0.join("long.txt");
    let text: String = (1..=300).map(|n| format!("linjen æ {n}\n")).collect();
    std::fs::write(&path, text).unwrap();
    let caret = |app: &mut EditorApp| app.with_doc_for_tests(1, |d| d.sel.caret);
    app.open_at_for_tests(path.clone(), (257, 9));
    let at = caret(&mut app);
    assert_eq!((at.line, at.col), (256, 9), "the column counts letters");
    let top = app.scroll_for_tests(1).1;
    assert!(top > 100.0 * 17.0, "{top}");
    app.show_tab_for_tests(1, 0);
    for (asked, want) in [
        ((3, 0), (2, 0)),
        ((3, 9999), (2, "linjen æ 3".len())),
        ((0, 7), (2, "linjen æ 3".len())),
        ((u32::MAX, u32::MAX), (299, "linjen æ 300".len())),
        ((1, 1), (0, 0)),
    ] {
        app.open_at_for_tests(path.clone(), asked);
        let at = caret(&mut app);
        assert_eq!((at.line, at.col), want, "{asked:?}");
    }
    assert_eq!(app.scroll_for_tests(1).1, 0.0);
}

#[test]
fn tabs_open_switch_and_close_one_at_a_time() {
    let scratch = Scratch::new("tabs");
    let mut app = design_window(&scratch, 1.0, false);
    let names = |app: &EditorApp| -> Vec<(String, bool, bool)> { app.tabs_for_tests(1) };
    assert_eq!(
        names(&app),
        [
            ("shell.md".to_owned(), false, true),
            ("sash.toml".to_owned(), false, false),
            ("todo.txt".to_owned(), false, false)
        ]
    );
    // Changes in two tabs; the window's close asks for each in turn.
    app.with_doc_for_tests(1, |d| d.type_text("A"));
    app.show_tab_for_tests(1, 2);
    app.with_doc_for_tests(1, |d| d.type_text("B"));
    assert!(names(&app).iter().map(|t| t.1).eq([true, false, true]));
    app.close_window_for_tests(1);
    assert!(app.asking_for_tests(1));
    assert_eq!(
        names(&app)[0],
        ("shell.md".to_owned(), true, true),
        "the first asks first"
    );
    // Cancel stops the whole close.
    app.answer_for_tests(1, "Cancel");
    assert!(!app.asking_for_tests(1));
    assert_eq!(app.windows_for_tests(), 1);
    assert_eq!(names(&app).len(), 3);
    // Again: don't save the first, then the next with changes asks.
    app.close_window_for_tests(1);
    app.answer_for_tests(1, "Don't save");
    assert_eq!(app.windows_for_tests(), 1);
    assert!(app.asking_for_tests(1));
    assert_eq!(names(&app).len(), 2);
    assert_eq!(names(&app)[1], ("todo.txt".to_owned(), true, true));
    // Saving it closes it; the tab with no changes goes without asking, and the
    // window with it.
    app.answer_for_tests(1, "Save");
    assert_eq!(app.windows_for_tests(), 0);
    assert_eq!(
        std::fs::read_to_string(scratch.0.join("sash-notes/todo.txt")).unwrap(),
        "Bmilk\n"
    );
    assert_eq!(
        std::fs::read_to_string(scratch.0.join("sash-notes/shell.md")).unwrap(),
        MARKDOWN,
        "not saved"
    );
}

#[test]
fn the_folder_tree_and_the_outline() {
    let scratch = Scratch::new("side");
    let mut app = design_window(&scratch, 1.0, false);
    // The root opened, folders first, hidden files left out, then the outline.
    assert_eq!(
        app.sidebar_rows_for_tests(1),
        [
            "sash-notes",
            "sketches",
            "apps.md",
            "sash.toml",
            "shell.md",
            "todo.txt",
            "wm.md",
            "Shell notes",
            "Tasks"
        ]
    );
    // A folder opens and closes.
    assert!(app.press_row_for_tests(1, "sketches"));
    assert!(
        app.sidebar_rows_for_tests(1)
            .contains(&"dock.md".to_owned())
    );
    assert!(app.press_row_for_tests(1, "sketches"));
    assert!(
        !app.sidebar_rows_for_tests(1)
            .contains(&"dock.md".to_owned())
    );
    // A heading moves the caret; the outline follows it.
    assert!(app.press_row_for_tests(1, "Tasks"));
    assert_eq!(app.status_for_tests(1)[0], "Ln 5, Col 1");
    assert_eq!(app.outline_for_tests(1).1, Some(1));
    // A heading typed in shows; one inside a fence does not.
    app.with_doc_for_tests(1, |d| {
        d.doc_end(false);
        d.type_text("\n## Later\n```\n# not\n```\n");
    });
    let (outline, _) = app.outline_for_tests(1);
    assert_eq!(
        outline,
        [
            (1, "Shell notes".to_owned()),
            (2, "Tasks".to_owned()),
            (2, "Later".to_owned())
        ]
    );
    // A file opens in a new tab; opening it again shows that tab.
    assert!(app.press_row_for_tests(1, "wm.md"));
    assert_eq!(app.tabs_for_tests(1).len(), 4);
    assert_eq!(app.tabs_for_tests(1)[1], ("wm.md".to_owned(), false, true));
    app.show_tab_for_tests(1, 0);
    assert!(app.press_row_for_tests(1, "wm.md"));
    assert_eq!(app.tabs_for_tests(1).len(), 4);
    assert!(app.tabs_for_tests(1)[1].2);
    // TOML: its tables.
    app.show_tab_for_tests(1, 2);
    assert_eq!(
        app.outline_for_tests(1).0,
        [(1, "dock".to_owned()), (1, "launcher".to_owned())]
    );
}

#[test]
fn the_wheel_goes_where_the_pointer_is() {
    let scratch = Scratch::new("wheel");
    let long: String = (0..400).map(|k| format!("# Heading {k}\n")).collect();
    let dir = notes(&scratch);
    let path = dir.join("long.md");
    std::fs::write(&path, &long).unwrap();
    let mut app = EditorApp::new(Vec::new(), Some(scratch.0.clone()));
    app.window_for_tests(1, Some(path), &long, SIZE, 1.0);
    let before = app.sidebar_rows_for_tests(1);
    // Over the outline (the sidebar's lower half): the outline scrolls, the text not.
    app.wheel_for_tests(1, 100.0, 600.0, 3.0 * 29.0);
    assert_eq!(app.scroll_for_tests(1), (0.0, 0.0));
    let after = app.sidebar_rows_for_tests(1);
    assert_ne!(before, after, "the outline moved");
    assert!(after.contains(&"Heading 3".to_owned()));
    assert!(!after.contains(&"Heading 0".to_owned()));
    // Over the text: the text scrolls.
    app.wheel_for_tests(1, 600.0, 300.0, 69.0);
    assert_eq!(app.scroll_for_tests(1), (0.0, 69.0));
}

/// Tabs that do not fit are in the menu, first; Ctrl+Tab brings the next one into the bar.
#[test]
fn many_tabs_are_in_the_bar_and_the_menu() {
    use sash_ui::input::Key;
    let scratch = Scratch::new("many");
    let mut app = window(&scratch, "the-first-of-many.md", "x\n", 1.0, false);
    for k in 0..12 {
        app.tab_for_tests(1, None, &format!("tab {k}\n"));
    }
    assert_eq!(app.tabs_for_tests(1).len(), 13);
    app.look_for_tests(1, bar(Some(102), true));
    let (w, h, px) = app.render_for_tests(1);
    golden("editor-many-tabs-dark-x1", &px, w, h);
    assert_eq!(app.issues_for_tests(1), 0);
    // The last tab is shown and in the bar; the first is in the menu.
    assert!(app.tab_rect_for_tests(1, 12).is_some());
    assert!(app.tab_rect_for_tests(1, 0).is_none());
    press(&mut app, "Menu");
    assert!(app.tab_rect_for_tests(1, 0).is_some(), "in the menu");
    let (w, h, px) = app.render_for_tests(1);
    golden("editor-many-tabs-menu-dark-x1", &px, w, h);
    check_reach(app.ui_for_tests(1), "the menu");
    let first = app.tab_rect_for_tests(1, 0).unwrap();
    click(&mut app, first);
    assert!(app.tabs_for_tests(1)[0].2, "shown from the menu");
    assert!(app.text_focused_for_tests(1));
    assert!(app.tab_rect_for_tests(1, 0).unwrap().1 < 34, "in the bar");
    assert!(app.tab_rect_for_tests(1, 12).is_none());
    // Ctrl+Tab goes back round to the last and brings it into the bar.
    app.ctrl_key_for_tests(1, Key::Tab, true);
    assert!(app.tab_rect_for_tests(1, 12).unwrap().1 < 34);
    // The wheel over the bar moves the tabs, one a notch, and not the text under it; the
    // shown tab stays shown.
    for _ in 0..13 {
        app.wheel_for_tests(1, 400.0, 17.0, -55.0);
    }
    assert!(app.tab_rect_for_tests(1, 0).is_some());
    app.wheel_for_tests(1, 400.0, 17.0, 55.0);
    assert!(app.tab_rect_for_tests(1, 0).is_none());
    assert!(app.tab_rect_for_tests(1, 1).is_some());
    assert!(app.tabs_for_tests(1)[12].2);
    assert_eq!(app.scroll_for_tests(1), (0.0, 0.0));
}

fn click(app: &mut EditorApp, (x, y, w, h): (i32, i32, i32, i32)) {
    use sash_ui::input::Pointer;
    let (x, y) = (f64::from(x + w / 2), f64::from(y + h / 2));
    app.pointer_for_tests(1, Pointer::Motion { x, y });
    app.pointer_for_tests(1, Pointer::Press { x, y });
    app.pointer_for_tests(1, Pointer::Release { x, y });
}

/// The bar as sash-wm gives it: its buttons at the left, or none in a tile.
fn bar(buttons: Option<i32>, focused: bool) -> WindowLook {
    WindowLook {
        bar_buttons: buttons,
        focused,
        ..Default::default()
    }
}

/// The tabs, New tab, Find, the sidebar's toggle and the menu are the editor's in the bar;
/// the rest is sash-wm's to drag. While the menu is open the whole bar is the editor's, and
/// a press beside it only closes it.
#[test]
fn the_things_in_the_bar() {
    let scratch = Scratch::new("bar");
    for (scale, light, name) in [
        (1.0, false, "dark-x1"),
        (1.5, false, "dark-x1_5"),
        (1.0, true, "light-x1"),
    ] {
        let mut app = design_window(&scratch, scale, light);
        app.with_doc_for_tests(1, |d| d.type_text("x"));
        app.look_for_tests(1, bar(Some(102), true));
        let (w, h, px) = app.render_for_tests(1);
        golden(&format!("editor-bar-{name}"), &px, w, h);
    }
    let mut app = design_window(&scratch, 1.0, false);
    app.look_for_tests(1, bar(Some(102), true));
    app.with_doc_for_tests(1, |d| d.type_text("x"));
    let items = app.bar_items_for_tests(1).to_vec();
    let mut end = 113;
    let mut free = 0;
    for r in items.iter().filter(|r| r.w != 22) {
        assert_eq!((r.y, r.h), (3, 28));
        free = free.max(r.x - end);
        end = end.max(r.right());
    }
    assert!(items[0].x == 113 && free >= 55, "{items:?}");
    assert_eq!(end, SIZE.0 - 5);
    press(&mut app, "Menu");
    let whole = sash_ui::Rect::new(0, 0, SIZE.0, 34);
    assert_eq!(app.bar_items_for_tests(1), [whole]);
    let (w, h, px) = app.render_for_tests(1);
    golden("editor-bar-menu-dark-x1", &px, w, h);
    let text = app.text_for_tests(1);
    click(&mut app, (400, 400, 10, 10));
    assert_eq!(app.bar_items_for_tests(1), items);
    assert!(app.text_focused_for_tests(1) && app.text_for_tests(1) == text);
    // Behind another window, and in a tile.
    app.look_for_tests(1, bar(Some(102), false));
    let (w, h, px) = app.render_for_tests(1);
    golden("editor-bar-behind-dark-x1", &px, w, h);
    app.look_for_tests(1, bar(Some(0), true));
    assert_eq!(app.bar_items_for_tests(1)[0].x, 5);
}

/// Each way of closing in the window asks about text that is not saved: a tab's cross,
/// Ctrl+W, and Close tab and Close window in the menu. (The window's own closing, from the
/// bar, its menu or a key, is one event: `close_window_for_tests`, and the test in sash-wm.)
#[test]
fn every_way_of_closing_asks() {
    let scratch = Scratch::new("ways");
    let mut app = design_window(&scratch, 1.0, false);
    app.look_for_tests(1, bar(Some(102), true));
    app.with_doc_for_tests(1, |d| d.type_text("x"));
    let asked = |app: &mut EditorApp, how: &str| {
        assert!(app.asking_for_tests(1), "{how}");
        app.answer_for_tests(1, "Cancel");
        assert_eq!(app.tabs_for_tests(1).len(), 3, "{how}");
        assert!(app.modified_for_tests(1), "{how}");
    };
    let cross = app.tab_close_rect_for_tests(1, 0).expect("the cross");
    click(&mut app, cross);
    asked(&mut app, "the tab's cross");
    app.input_for_tests(1, sash_ui::Input::Shortcut('w'));
    asked(&mut app, "Ctrl+W");
    for row in ["Close tab", "Close window"] {
        press(&mut app, "Menu");
        press(&mut app, row);
        asked(&mut app, row);
    }
    // From another tab too: the one that is not saved is shown for the question.
    app.show_tab_for_tests(1, 1);
    app.close_window_for_tests(1);
    assert!(app.tabs_for_tests(1)[0].2);
    asked(&mut app, "the window");
}

/// The pointer over a tab shows a close button in it; a press closes that tab and the
/// shown tab stays shown. Nothing moves when it appears.
#[test]
fn a_hovered_tab_shows_its_close_button() {
    use sash_ui::input::Pointer;
    let scratch = Scratch::new("hover");
    let mut app = design_window(&scratch, 1.0, false);
    app.render_for_tests(1);
    assert!(
        app.tab_close_rect_for_tests(1, 0).is_some(),
        "the shown tab's"
    );
    assert_eq!(app.tab_close_rect_for_tests(1, 1), None);
    let before = app.tab_rect_for_tests(1, 1).unwrap();
    let (x, y, w, h) = before;
    app.pointer_for_tests(
        1,
        Pointer::Motion {
            x: f64::from(x + 20),
            y: f64::from(y + h / 2),
        },
    );
    let (px_w, px_h, px) = app.render_for_tests(1);
    golden("editor-tab-hover-dark-x1", &px, px_w, px_h);
    assert_eq!(
        app.tab_rect_for_tests(1, 1),
        Some(before),
        "the tab keeps its place"
    );
    let (cx, cy, cw, ch) = app.tab_close_rect_for_tests(1, 1).expect("a close button");
    assert!(cx > x && cx + cw <= x + w, "inside the tab");
    // On the button, then a press: sash.toml closes, shell.md stays shown.
    let (bx, by) = (f64::from(cx + cw / 2), f64::from(cy + ch / 2));
    app.pointer_for_tests(1, Pointer::Motion { x: bx, y: by });
    app.render_for_tests(1);
    app.pointer_for_tests(1, Pointer::Press { x: bx, y: by });
    app.pointer_for_tests(1, Pointer::Release { x: bx, y: by });
    let tabs = app.tabs_for_tests(1);
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs[0], ("shell.md".to_owned(), false, true));
    assert_eq!(tabs[1].0, "todo.txt");
    // Away from the tabs: no button.
    app.pointer_for_tests(1, Pointer::Motion { x: 600.0, y: 300.0 });
    app.render_for_tests(1);
    assert_eq!(app.tab_close_rect_for_tests(1, 1), None);
    // A tab with changes asks first, shown for the question.
    app.show_tab_for_tests(1, 1);
    app.with_doc_for_tests(1, |d| d.type_text("x"));
    app.show_tab_for_tests(1, 0);
    app.render_for_tests(1);
    let (x, y, _, h) = app.tab_rect_for_tests(1, 1).unwrap();
    app.pointer_for_tests(
        1,
        Pointer::Motion {
            x: f64::from(x + 20),
            y: f64::from(y + h / 2),
        },
    );
    app.render_for_tests(1);
    let (cx, cy, cw, ch) = app.tab_close_rect_for_tests(1, 1).unwrap();
    let (bx, by) = (f64::from(cx + cw / 2), f64::from(cy + ch / 2));
    app.pointer_for_tests(1, Pointer::Motion { x: bx, y: by });
    app.render_for_tests(1);
    app.pointer_for_tests(1, Pointer::Press { x: bx, y: by });
    app.pointer_for_tests(1, Pointer::Release { x: bx, y: by });
    assert!(app.asking_for_tests(1));
    assert!(
        app.tabs_for_tests(1)[1].2,
        "todo.txt shown for the question"
    );
}

#[test]
fn closing_a_tab_with_changes_asks_and_leaves_the_rest() {
    let scratch = Scratch::new("closetab");
    let mut app = design_window(&scratch, 1.0, false);
    app.show_tab_for_tests(1, 1);
    app.with_doc_for_tests(1, |d| d.type_text("x"));
    app.close_tab_for_tests(1);
    assert!(app.asking_for_tests(1));
    app.answer_for_tests(1, "Don't save");
    assert!(!app.asking_for_tests(1));
    let tabs = app.tabs_for_tests(1);
    assert_eq!(tabs.len(), 2);
    assert_eq!(
        tabs[1],
        ("todo.txt".to_owned(), false, true),
        "the next one shows"
    );
    assert_eq!(
        std::fs::read_to_string(scratch.0.join("sash-notes/sash.toml")).unwrap(),
        TOML
    );
    // A tab without changes closes without asking.
    app.close_tab_for_tests(1);
    assert!(!app.asking_for_tests(1));
    assert_eq!(app.tabs_for_tests(1).len(), 1);
}

/// While "Save changes?" is up, nothing shows another tab under it: tabs, "+", the
/// sidebar and Ctrl+Tab wait; a file sent from outside calls the question off first.
#[test]
fn the_question_stays_with_its_tab() {
    let scratch = Scratch::new("stays");
    let mut app = design_window(&scratch, 1.0, false);
    app.show_tab_for_tests(1, 2);
    app.with_doc_for_tests(1, |d| d.type_text("B"));
    app.show_tab_for_tests(1, 0);
    app.with_doc_for_tests(1, |d| d.type_text("A"));
    app.close_tab_for_tests(1);
    assert!(app.asking_for_tests(1));
    // The sidebar's todo.txt (open, with changes, in tab 3) does not take its place.
    assert!(app.press_row_for_tests(1, "todo.txt"));
    app.show_tab_for_tests(1, 2);
    app.tab_for_tests(1, None, "");
    assert_eq!(app.tabs_for_tests(1).len(), 3);
    assert!(app.tabs_for_tests(1)[0].2, "shell.md still shown");
    // Don't save drops shell.md's change only.
    app.answer_for_tests(1, "Don't save");
    let tabs = app.tabs_for_tests(1);
    assert_eq!(tabs.len(), 2);
    assert_eq!(tabs[1].0, "todo.txt");
    assert!(tabs[1].1, "todo.txt keeps its change");
    // A file from outside: the question goes, the file's tab shows.
    app.close_tab_for_tests(1);
    assert!(!app.asking_for_tests(1), "sash.toml had no change");
    app.show_tab_for_tests(1, 0);
    app.close_tab_for_tests(1);
    assert!(app.asking_for_tests(1));
    app.open_for_tests(scratch.0.join("sash-notes/wm.md"));
    assert!(!app.asking_for_tests(1));
    assert_eq!(app.tabs_for_tests(1).last().unwrap().0, "wm.md");
    assert!(app.tabs_for_tests(1).last().unwrap().2);
}

/// A paste goes into the tab it was asked from, never into one shown since.
#[test]
fn a_paste_lands_only_in_its_tab() {
    let scratch = Scratch::new("paste");
    let mut app = design_window(&scratch, 1.0, false);
    app.show_tab_for_tests(1, 2);
    let tag = app.paste_tag_for_tests(1);
    app.show_tab_for_tests(1, 0);
    app.pasted_for_tests(tag, "PASTED");
    assert!(app.texts_for_tests().iter().all(|t| !t.contains("PASTED")));
    app.show_tab_for_tests(1, 2);
    app.pasted_for_tests(tag, "PASTED");
    assert!(app.text_for_tests(1).contains("PASTED"));
}

/// The keyboard reaches rows the sidebar has not built yet: Down past the last
/// heading shown scrolls the outline a row.
#[test]
fn the_keyboard_reaches_every_sidebar_row() {
    use sash_ui::input::Key;
    let scratch = Scratch::new("keys");
    let long: String = (0..60).map(|k| format!("# Heading {k}\n")).collect();
    let dir = notes(&scratch);
    let path = dir.join("long.md");
    std::fs::write(&path, &long).unwrap();
    let mut app = EditorApp::new(Vec::new(), Some(scratch.0.clone()));
    app.window_for_tests(1, Some(path), &long, SIZE, 1.0);
    let rows = app.sidebar_rows_for_tests(1);
    let last = rows.last().unwrap().clone();
    assert_ne!(last, "Heading 59");
    app.focus_row_for_tests(1, &last);
    for _ in 0..80 {
        app.key_for_tests(1, Key::Down);
    }
    assert_eq!(app.focused_row_for_tests(1).as_deref(), Some("Heading 59"));
    for _ in 0..80 {
        app.key_for_tests(1, Key::Up);
    }
    assert!(
        app.sidebar_rows_for_tests(1)
            .contains(&"Heading 0".to_owned())
    );
}

/// The library writes nothing to stdout or stderr and logs nothing: file names, paths
/// and text never leave the window (main.rs prints only a panic's location and a
/// connection error).
#[test]
fn the_library_prints_nothing() {
    let src = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut checked = 0;
    for entry in std::fs::read_dir(&src).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|e| e != "rs") || path.ends_with("main.rs") {
            continue;
        }
        let text = std::fs::read_to_string(&path).unwrap();
        for bad in [
            "println!",
            "eprintln!",
            "print!",
            "eprint!",
            "dbg!",
            "log::",
            "tracing::",
        ] {
            assert!(!text.contains(bad), "{} uses {bad}", path.display());
        }
        checked += 1;
    }
    assert!(checked >= 8, "only {checked} files checked");
}

/// Windows of any size (owner, 2026-12-19): with the folder sidebar and two tabs,
/// nothing shows outside its parent or the window, and from the minimum width up Tab
/// brings every control it stops at into view; goldens at two small sizes.
#[test]
fn the_window_fits_any_size() {
    let scratch = Scratch::new("fits-any");
    for (w, h) in [
        (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32),
        (400, 300),
        (640, 400),
        (900, 300),
        (2560, 400),
        (1280, 360),
    ] {
        let d = notes(&scratch);
        let mut app = EditorApp::new(Vec::new(), Some(scratch.0.clone()));
        app.window_for_tests(1, Some(d.join("shell.md")), MARKDOWN, (w, h), 1.0);
        app.look_for_tests(1, focused());
        app.tab_for_tests(1, Some(d.join("sash.toml")), TOML);
        app.show_tab_for_tests(1, 0);
        app.sidebar_for_tests(1, true);
        if (w, h) == (640, 400) || (w, h) == (900, 300) {
            app.look_for_tests(1, bar(Some(102), true));
            let (pw, ph, p) = app.render_for_tests(1);
            golden(&format!("editor-small-{w}x{h}-dark-x1"), &p, pw, ph);
        }
        let ui = app.ui_for_tests(1);
        let issues = ui.layout_issues();
        assert!(issues.is_empty(), "{w}x{h}: {issues:?}");
        if w < MIN_WINDOW.0 as i32 {
            continue;
        }
        let mut seen = Vec::new();
        for _ in 0..80 {
            ui.key(sash_ui::Key::Tab, std::time::Duration::ZERO);
            let Some(f) = ui.focused() else { break };
            if seen.contains(&f) {
                break;
            }
            seen.push(f);
            assert!(
                ui.fully_shown(f),
                "{w}x{h}: control {} not in view",
                seen.len()
            );
        }
    }
}

/// The window's controls stay reachable: nothing shows outside its parent or the window,
/// and Tab brings every control it stops at into view.
fn check_reach(ui: &mut sash_ui::Ui, what: &str) {
    let issues = ui.layout_issues();
    assert!(issues.is_empty(), "{what}: {issues:?}");
    let mut seen = Vec::new();
    for _ in 0..80 {
        ui.key(sash_ui::Key::Tab, std::time::Duration::ZERO);
        let Some(f) = ui.focused() else { break };
        if seen.contains(&f) {
            break;
        }
        seen.push(f);
        assert!(
            ui.fully_shown(f),
            "{what}: control {} not in view",
            seen.len()
        );
    }
}

/// The control named `name` in window 1 (its node), if shown.
fn control(app: &mut EditorApp, name: &str) -> Option<sash_ui::tree::NodeId> {
    let ui = app.ui_for_tests(1);
    ui.semantics()
        .into_iter()
        .find(|s| {
            s.name
                .is_some_and(|n| matches!(n, sash_ui::Text::Own(o) if o == name))
        })
        .map(|s| s.id)
}

fn press(app: &mut EditorApp, name: &str) {
    use sash_ui::input::Pointer;
    let node = control(app, name).unwrap_or_else(|| panic!("a control named {name}"));
    let r = app.ui_for_tests(1).tree().get(node).unwrap().rect();
    let (x, y) = (
        f64::from(r.x) + f64::from(r.w) / 2.0,
        f64::from(r.y) + f64::from(r.h) / 2.0,
    );
    app.pointer_for_tests(1, Pointer::Motion { x, y });
    app.pointer_for_tests(1, Pointer::Press { x, y });
    app.pointer_for_tests(1, Pointer::Release { x, y });
}

/// Collapsible sidebars (owner, 2026-12-19): the toggle (named for what it does, pressed
/// while shown) and Ctrl+B hide and show the folder sidebar; Ctrl+B in the text types
/// nothing.
#[test]
fn the_sidebar_toggles_by_click_and_by_key() {
    use sash_ui::sidebar::SidebarMode;
    let scratch = Scratch::new("toggle");
    let mut app = design_window(&scratch, 1.0, false);
    let toggle = control(&mut app, "Hide sidebar").expect("the toggle");
    assert_eq!(app.ui_for_tests(1).is_on(toggle), Some(true));
    press(&mut app, "Hide sidebar");
    let s = app.sidebar_state_for_tests(1);
    assert_eq!(s.mode(), SidebarMode::Hidden);
    assert!(s.hidden_by_hand());
    let toggle = control(&mut app, "Show sidebar").expect("renamed");
    assert_eq!(app.ui_for_tests(1).is_on(toggle), Some(false));
    assert!(
        app.sidebar_rows_for_tests(1).is_empty(),
        "the sidebar is gone"
    );
    let before = app.text_for_tests(1);
    app.input_for_tests(1, sash_ui::Input::Shortcut('b'));
    assert_eq!(app.sidebar_state_for_tests(1).mode(), SidebarMode::Docked);
    assert!(!app.sidebar_rows_for_tests(1).is_empty());
    assert_eq!(app.text_for_tests(1), before, "nothing typed");
}

/// Under 611 px the sidebar collapses by itself and comes back when the window grows,
/// unless the user hid it by hand (which survives any resize).
#[test]
fn the_sidebar_collapses_when_narrow_and_returns() {
    use sash_ui::sidebar::SidebarMode;
    let scratch = Scratch::new("narrow");
    let mut app = design_window(&scratch, 1.0, false);
    app.resize_for_tests(1, (610, 400));
    let s = app.sidebar_state_for_tests(1);
    assert_eq!(s.mode(), SidebarMode::Hidden);
    assert!(!s.hidden_by_hand());
    assert!(control(&mut app, "Show sidebar").is_some());
    app.resize_for_tests(1, (611, 400));
    assert_eq!(app.sidebar_state_for_tests(1).mode(), SidebarMode::Docked);
    press(&mut app, "Hide sidebar");
    app.resize_for_tests(1, (500, 400));
    app.resize_for_tests(1, (1100, 700));
    assert_eq!(
        app.sidebar_state_for_tests(1).mode(),
        SidebarMode::Hidden,
        "the user's choice stays"
    );
}

/// In a narrow window the toggle shows the sidebar over the text with the focus on its
/// first row; a heading from it, Escape or a press on the text beside it closes it and
/// the focus goes back to the text.
#[test]
fn a_narrow_window_shows_the_sidebar_over_the_text() {
    use sash_ui::{input::Key, input::Pointer, sidebar::SidebarMode};
    let scratch = Scratch::new("over");
    let (w, h) = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    let mut app = design_window(&scratch, 1.0, false);
    app.resize_for_tests(1, (w, h));
    app.input_for_tests(1, sash_ui::Input::Shortcut('b'));
    assert_eq!(app.sidebar_state_for_tests(1).mode(), SidebarMode::Over);
    assert!(app.focused_row_for_tests(1).is_some(), "on its first row");
    check_reach(app.ui_for_tests(1), "over");
    app.key_for_tests(1, Key::Escape);
    assert_eq!(app.sidebar_state_for_tests(1).mode(), SidebarMode::Hidden);
    assert!(app.text_focused_for_tests(1), "back in the text");
    press(&mut app, "Show sidebar");
    assert_eq!(app.sidebar_state_for_tests(1).mode(), SidebarMode::Over);
    assert!(app.press_row_for_tests(1, "Tasks"), "the heading Tasks");
    assert_eq!(app.sidebar_state_for_tests(1).mode(), SidebarMode::Hidden);
    press(&mut app, "Show sidebar");
    let before = app.text_for_tests(1);
    let (x, y) = (f64::from(w) - 20.0, f64::from(h) / 2.0);
    app.pointer_for_tests(1, Pointer::Motion { x, y });
    app.pointer_for_tests(1, Pointer::Press { x, y });
    app.pointer_for_tests(1, Pointer::Release { x, y });
    assert_eq!(app.sidebar_state_for_tests(1).mode(), SidebarMode::Hidden);
    assert!(app.text_focused_for_tests(1));
    assert_eq!(app.text_for_tests(1), before);
    press(&mut app, "Show sidebar");
    app.resize_for_tests(1, (900, h));
    assert_eq!(app.sidebar_state_for_tests(1).mode(), SidebarMode::Docked);
}

/// The minimum size: the sidebar collapsed by itself, and over the text (goldens,
/// looked at before keeping); the menu, find with replace and the question all reach
/// every control there.
#[test]
fn the_minimum_size_with_the_sidebar_collapsed() {
    let scratch = Scratch::new("minimum");
    let (w, h) = (MIN_WINDOW.0 as i32, MIN_WINDOW.1 as i32);
    let mut app = design_window(&scratch, 1.0, false);
    app.resize_for_tests(1, (w, h));
    let (pw, ph, p) = app.render_for_tests(1);
    golden(&format!("editor-collapsed-{w}x{h}-dark-x1"), &p, pw, ph);
    app.input_for_tests(1, sash_ui::Input::Shortcut('b'));
    let (pw, ph, p) = app.render_for_tests(1);
    golden(&format!("editor-over-{w}x{h}-dark-x1"), &p, pw, ph);
    app.input_for_tests(1, sash_ui::Input::Shortcut('b'));
    check_reach(app.ui_for_tests(1), "collapsed");
    press(&mut app, "Menu");
    check_reach(app.ui_for_tests(1), "menu");
    app.key_for_tests(1, sash_ui::input::Key::Escape);
    app.find_for_tests(1, "dock", Some("panel"));
    check_reach(app.ui_for_tests(1), "find and replace");
    let mut app = design_window(&scratch, 1.0, false);
    app.resize_for_tests(1, (w, h));
    app.ask_unsaved_for_tests(1);
    check_reach(app.ui_for_tests(1), "question");
    app.answer_for_tests(1, "Cancel");
    app.input_for_tests(1, sash_ui::Input::Shortcut('o'));
    assert!(app.asking_for_tests(1));
    check_reach(app.ui_for_tests(1), "open");
}

#[path = "../../sash-ui/tests/support/gliding.rs"]
mod gliding;

fn long_file(scratch: &Scratch, size: (i32, i32), scale: f32) -> gliding::Window<EditorApp> {
    let text: String = (0..20_000)
        .map(|i| {
            format!(
                "    let line_{i} = \"text {}\".len() + {i}; // a note\n",
                i % 97
            )
        })
        .collect();
    let path = scratch.0.join("long.rs");
    std::fs::write(&path, &text).unwrap();
    let mut app = EditorApp::new(Vec::new(), Some(scratch.0.clone()));
    app.window_for_tests(gliding::SURFACE, Some(path), &text, size, scale);
    app.look_for_tests(gliding::SURFACE, focused());
    let mut w = gliding::Window::new(app, gliding::SURFACE, size);
    let px = |v: i32| (v as f32 * scale).round() as u32;
    (w.size, w.scale) = ((px(size.0), px(size.1)), scale);
    w
}

/// Smooth scrolling (owner, 2026-12-26): the text, with lines cut at both edges on the
/// way.
#[test]
fn the_text_glides() {
    let scratch = Scratch::new("glide");
    for scale in [1.0, 1.5, 2.0] {
        gliding::glides_as_it_jumps(
            &format!("editor-{scale}"),
            || long_file(&scratch, SIZE, scale),
            (500.0, 300.0),
            4,
        );
    }
}

/// A click while the text glides puts the cursor in the line drawn under the pointer.
#[test]
fn a_click_while_the_text_glides_hits_what_is_seen() {
    let scratch = Scratch::new("glide-click");
    let _on = gliding::Smooth::on();
    let mut w = long_file(&scratch, SIZE, 1.0);
    w.point((500.0, 300.0));
    for _ in 0..20 {
        w.wheel(55.0);
    }
    w.frame(gliding::ms(12));
    let target = w.app.scroll_for_tests(gliding::SURFACE).1;
    w.input(sash_ui::Input::Pointer(sash_ui::Pointer::Press {
        x: 500.0,
        y: 300.0,
    }));
    w.input(sash_ui::Input::Pointer(sash_ui::Pointer::Release {
        x: 500.0,
        y: 300.0,
    }));
    let stopped = w.app.scroll_for_tests(gliding::SURFACE).1;
    assert!(
        stopped < target,
        "it stopped where it was: {stopped} {target}"
    );
    assert!(!w.moving());
}

/// Measurement only (--release --ignored --nocapture).
#[test]
#[ignore = "a measurement"]
fn glide_speed() {
    let scratch = Scratch::new("glide-speed");
    for size in gliding::SIZES {
        let mut w = long_file(&scratch, size, 1.0);
        gliding::measure("Text Editor", &mut w, (500.0, 300.0));
    }
}
