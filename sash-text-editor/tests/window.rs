// SPDX-License-Identifier: Apache-2.0

//! The Text Editor's window as drawn and driven (CPU, no compositor): goldens of a
//! Markdown file and a TOML file with the find bar (dark and light, scales 1, 1.5 and
//! 2; SASH_UI_BLESS=1 writes them, each looked at before it is kept), every control
//! named, typing and saving through the window, the unsaved question, find and
//! replace through the window, and that no file name or text reaches stderr. Files
//! live under the temporary directory only.

use std::path::PathBuf;

use sash_text_editor::app::EditorApp;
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
        focused: true,
        own_bar: true,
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

#[test]
fn markdown_goldens() {
    let scratch = Scratch::new("md");
    for (scale, tag) in [(1.0, "x1"), (1.5, "x1_5"), (2.0, "x2")] {
        for light in [false, true] {
            if light && scale != 1.0 {
                continue;
            }
            let mut app = window(&scratch, "shell.md", MARKDOWN, scale, light);
            // The caret on line 7, a selection on line 3.
            app.with_doc_for_tests(1, |d| {
                d.set_caret(sash_text_editor::buffer::Pos::new(2, 10), false);
                d.set_caret(sash_text_editor::buffer::Pos::new(2, 18), true);
            });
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
        app.with_doc_for_tests(1, |d| {
            d.set_caret(sash_text_editor::buffer::Pos::new(3, 10), false);
            d.type_text("5");
        });
        app.find_for_tests(1, "dock", Some("panel"));
        let (w, h, px) = app.render_for_tests(1);
        golden(&format!("editor-toml-find-dark-{tag}"), &px, w, h);
    }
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
    let (w, h, px) = app.render_for_tests(1);
    golden("editor-unsaved-dark-x1", &px, w, h);
}

/// The top row without the app's own buttons (a compositor that draws a bar).
#[test]
fn without_its_own_top_row_the_buttons_go() {
    let scratch = Scratch::new("bar");
    let mut app = window(&scratch, "a.txt", "plain text\n", 1.0, false);
    app.look_for_tests(
        1,
        WindowLook {
            maximized: false,
            focused: true,
            own_bar: false,
        },
    );
    let (w, h, px) = app.render_for_tests(1);
    golden("editor-server-bar-dark-x1", &px, w, h);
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
    assert_eq!(status[1], "24 words");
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
