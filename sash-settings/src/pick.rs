// SPDX-License-Identifier: Apache-2.0

//! Pictures you pick: a profile picture (owner, 2027-01-01; the Users page's Change
//! picture), and wallpapers (owner, 2026-12-18): the Appearance page's Add opens the file
//! dialog through the desktop portal (sash_files::choose; Sash's own
//! dialog, served by sash-shell), and the pictures picked
//! are kept in a small file under ~/.local/state/sash/ until removed.
//!
//! Paths are the user's data (client text): never logged or recorded. Only local
//! `file://` URIs of pictures the wallpaper accepts are kept (sash-wm's `wallpaper`
//! rule: absolute, at most 4096 bytes, no control characters, .png, .jpg, .jpeg or
//! .svg in any case).

use std::{
    collections::HashMap,
    io::Write,
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

use sash_files::choose::{self, Answer};
use zbus::zvariant::Value;

/// The kept list holds at most this many pictures (PROPOSAL).
pub const MAX_PICKS: usize = 34;
/// A kept path is at most this long (sash-wm's `wallpaper` value).
pub const MAX_PATH: usize = 4096;
/// The kept list's file name under the state directory.
pub const FILE: &str = "wallpapers";
/// The file is never read past this size.
const MAX_FILE: u64 = (MAX_PICKS * (MAX_PATH + 1)) as u64;
/// URIs read from one answer at most (the dialog's own cap is 1024).
const MAX_URIS: usize = 1024;

/// What the file dialog is opened for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum For {
    /// Pictures for the wallpaper row, several at once.
    Wallpapers,
    /// Your profile picture: one, and no SVG (AccountsService keeps a bitmap of a file).
    Profile,
}

/// Opens the file dialog and waits for its answer.
pub type Picker = std::sync::Arc<dyn Fn(For) -> Picked + Send + Sync>;

/// What a pick came to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Picked {
    /// The pictures chosen (only those a wallpaper can be), and whether other files
    /// were chosen and left out.
    Files(Vec<String>, bool),
    /// The dialog was closed without a choice.
    Cancelled,
    /// No dialog could be shown, and why.
    Unavailable(Unavailable),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Unavailable {
    /// No session bus.
    NoBus,
    /// Nothing serves the file chooser portal.
    NoPortal,
    /// The portal failed or went away before answering.
    Failed,
}

impl Unavailable {
    /// What the page says.
    pub fn reason(self) -> &'static str {
        match self {
            Unavailable::NoBus => {
                "Choosing pictures needs the file dialog, and Settings cannot reach the session bus."
            }
            Unavailable::NoPortal => {
                "Choosing pictures needs the file dialog, and no desktop portal is running."
            }
            Unavailable::Failed => "The file dialog could not be shown. Try again.",
        }
    }
}

/// Opens the file dialog on the session bus and waits for the answer (call it on a
/// thread of its own).
pub fn pick_on_session(what: For) -> Picked {
    match zbus::blocking::Connection::session() {
        Ok(c) => pick_pictures(&c, what),
        Err(_) => Picked::Unavailable(Unavailable::NoBus),
    }
}

/// Opens the file dialog on the bus at `address` (tests: a private bus).
pub fn pick_on(address: &str, what: For) -> Picked {
    let connection = address
        .parse::<zbus::Address>()
        .ok()
        .and_then(|a| zbus::blocking::connection::Builder::address(a).ok())
        .and_then(|b| b.build().ok());
    match connection {
        Some(c) => pick_pictures(&c, what),
        None => Picked::Unavailable(Unavailable::NoBus),
    }
}

/// The filter offered: the pictures it can be, by type and by name in any case.
fn filters(what: For) -> Vec<(String, Vec<(u32, String)>)> {
    let (types, names): (&[&str], &[&str]) = match what {
        For::Wallpapers => (
            &["image/png", "image/jpeg", "image/svg+xml"],
            &["png", "jpg", "jpeg", "svg"],
        ),
        For::Profile => (&["image/png", "image/jpeg"], &["png", "jpg", "jpeg"]),
    };
    let mut patterns: Vec<(u32, String)> = types.iter().map(|m| (1, (*m).to_owned())).collect();
    for ext in names {
        let any_case: String = ext
            .chars()
            .map(|c| format!("[{}{}]", c, c.to_ascii_uppercase()))
            .collect();
        patterns.push((0, format!("*.{any_case}")));
    }
    vec![("Pictures".to_owned(), patterns)]
}

/// Opens the file dialog over `connection` (a connection of its own: its match rules
/// end with it) and waits for the answer.
pub fn pick_pictures(connection: &zbus::blocking::Connection, what: For) -> Picked {
    let (title, accept, several) = match what {
        For::Wallpapers => ("Add wallpapers", "Add", true),
        For::Profile => ("Choose a profile picture", "Choose", false),
    };
    let options = HashMap::from([
        ("multiple", Value::from(several)),
        ("modal", Value::from(false)),
        ("accept_label", Value::from(accept)),
        ("filters", Value::from(filters(what))),
    ]);
    match choose::open_file(connection, title, options) {
        Answer::Uris(uris) => pictures_from(&uris),
        Answer::Cancelled => Picked::Cancelled,
        Answer::NoBus => Picked::Unavailable(Unavailable::NoBus),
        Answer::NoPortal => Picked::Unavailable(Unavailable::NoPortal),
        Answer::Failed => Picked::Unavailable(Unavailable::Failed),
    }
}

/// The pictures among the URIs an answer gave (the first MAX_URIS), each once.
pub fn pictures_from(uris: &[String]) -> Picked {
    let mut out: Vec<String> = Vec::new();
    let mut left_out = uris.len() > MAX_URIS;
    for uri in uris.iter().take(MAX_URIS) {
        match path_of(uri).filter(|p| is_wallpaper(p)) {
            Some(p) if !out.contains(&p) => out.push(p),
            Some(_) => {}
            None => left_out = true,
        }
    }
    Picked::Files(out, left_out)
}

/// A local `file://` URI (no host, or localhost) as a path, its escapes decoded; None
/// for anything else or a path that is not UTF-8.
pub fn path_of(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    let rest = rest.strip_prefix("localhost").unwrap_or(rest);
    if !rest.starts_with('/') || rest.len() > 3 * MAX_PATH {
        return None;
    }
    let bytes = rest.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' {
            let hex = std::str::from_utf8(bytes.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// What sash-wm's `wallpaper` value takes (besides empty), and no `..` parts.
pub fn is_wallpaper(path: &str) -> bool {
    path.starts_with('/')
        && path.len() <= MAX_PATH
        && !path.chars().any(char::is_control)
        && !Path::new(path)
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        && sash_ui::wallpaper::is_picture(&path.to_ascii_lowercase())
}

/// The pictures kept in the wallpaper row, newest pick first, and where they are kept
/// (None: in memory only).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Picks {
    pub list: Vec<String>,
    file: Option<PathBuf>,
}

/// What adding pictures came to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Added {
    pub added: usize,
    /// Already in the list.
    pub kept: usize,
    /// Left out: the list was full.
    pub full: usize,
    /// The file could not be written.
    pub unsaved: bool,
}

impl Picks {
    /// Where Settings keeps the list: `$XDG_STATE_HOME/sash/wallpapers`, else under
    /// `~/.local/state/sash/`.
    pub fn session_file() -> Option<PathBuf> {
        sash_shell::recents::state_dir().map(|d| d.join(FILE))
    }

    /// Reads the list kept in `file` (missing or unreadable: empty); lines that are
    /// not a wallpaper path are skipped, past MAX_PICKS ignored.
    pub fn load(file: Option<PathBuf>) -> Self {
        let mut list = Vec::new();
        if let Some(f) = &file
            && let Ok(meta) = std::fs::symlink_metadata(f)
            && meta.is_file()
            && meta.len() <= MAX_FILE
            && let Ok(text) = sash_ui::plain::read_text(f, MAX_FILE)
        {
            for line in text.lines() {
                if list.len() == MAX_PICKS {
                    break;
                }
                if is_wallpaper(line) && !list.iter().any(|p: &String| p == line) {
                    list.push(line.to_owned());
                }
            }
        }
        Self { list, file }
    }

    /// The kept pictures whose files are there (a missing one is hidden, not
    /// forgotten: a drive may be away).
    pub fn present(&self) -> Vec<String> {
        self.list
            .iter()
            .filter(|p| Path::new(p).is_file())
            .cloned()
            .collect()
    }

    /// Adds pictures (each once, newest first, never past MAX_PICKS) and writes the file.
    pub fn add(&mut self, paths: &[String]) -> Added {
        let mut out = Added::default();
        let mut new = Vec::new();
        for p in paths {
            if !is_wallpaper(p) {
                continue;
            }
            if self.list.contains(p) || new.contains(p) {
                out.kept += 1;
            } else if self.list.len() + new.len() >= MAX_PICKS {
                out.full += 1;
            } else {
                new.push(p.clone());
            }
        }
        out.added = new.len();
        if out.added > 0 {
            new.append(&mut self.list);
            self.list = new;
            out.unsaved = self.save().is_err();
        }
        out
    }

    /// Takes a picture out of the list: its place and path, for Undo.
    pub fn remove(&mut self, path: &str) -> Option<(usize, String, bool)> {
        let at = self.list.iter().position(|p| p == path)?;
        let p = self.list.remove(at);
        let unsaved = self.save().is_err();
        Some((at, p, unsaved))
    }

    /// Puts a removed picture back in its place (Undo); false when it could not be
    /// written.
    pub fn restore(&mut self, at: usize, path: String) -> bool {
        if self.list.contains(&path) || self.list.len() >= MAX_PICKS {
            return true;
        }
        self.list.insert(at.min(self.list.len()), path);
        self.save().is_ok()
    }

    /// Writes the list: the folder 0700, the file 0600, through a temporary file and a
    /// rename (a link at the name is replaced, never followed).
    pub fn save(&self) -> std::io::Result<()> {
        let Some(file) = &self.file else {
            return Ok(());
        };
        let dir = file.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
        std::fs::create_dir_all(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        let tmp = dir.join(format!(".{FILE}.{}", std::process::id()));
        {
            let mut f = std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&tmp)?;
            let mut text = String::new();
            for p in &self.list {
                text.push_str(p);
                text.push('\n');
            }
            f.write_all(text.as_bytes())?;
            f.sync_all()?;
        }
        std::fs::rename(&tmp, file)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_picture_uris_only() {
        assert_eq!(
            path_of("file:///home/a/My%20Pictures/sea.JPG").as_deref(),
            Some("/home/a/My Pictures/sea.JPG")
        );
        assert_eq!(path_of("file://localhost/x.png").as_deref(), Some("/x.png"));
        for bad in [
            "http://example.org/x.png",
            "file://host/x.png",
            "file://x.png",
            "file:///x%2",
            "file:///x%zz.png",
            "file:///bad%ff.png",
        ] {
            assert_eq!(path_of(bad), None, "{bad}");
        }
        assert!(is_wallpaper("/a/b.SVG"));
        assert!(is_wallpaper("/a/b.jpeg"));
        assert!(!is_wallpaper("/a/b.txt"));
        assert!(!is_wallpaper("relative.png"));
        assert!(!is_wallpaper("/a/../b.png"));
        assert!(!is_wallpaper("/a/line\nbreak.png"));
        assert!(!is_wallpaper(&format!("/{}.png", "a".repeat(MAX_PATH))));
        let uris: Vec<String> = [
            "file:///p/one.png",
            "file:///p/one.png",
            "file:///p/notes.txt",
            "file:///p/line%0Abreak.png",
            "https://example.org/two.png",
            "file:///p/two.svg",
        ]
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
        assert_eq!(
            pictures_from(&uris),
            Picked::Files(vec!["/p/one.png".into(), "/p/two.svg".into()], true)
        );
    }

    #[test]
    fn the_filter_takes_any_case() {
        let f = filters(For::Wallpapers);
        assert!(f[0].1.contains(&(0, "*.[pP][nN][gG]".to_owned())));
        assert!(f[0].1.contains(&(1, "image/svg+xml".to_owned())));
        let f = filters(For::Profile);
        assert!(f[0].1.contains(&(0, "*.[jJ][pP][eE][gG]".to_owned())));
        assert!(
            !f[0]
                .1
                .iter()
                .any(|(_, p)| p.contains("svg") || p.contains("sS"))
        );
    }

    fn scratch(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("sash-picks-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn the_list_is_kept_0600_newest_first_and_capped() {
        let dir = scratch("keep");
        let file = dir.join("sash").join(FILE);
        let mut picks = Picks::load(Some(file.clone()));
        assert!(picks.list.is_empty(), "no file: empty");
        let r = picks.add(&["/p/a.png".into(), "/p/b.jpg".into(), "/p/a.png".into()]);
        assert_eq!((r.added, r.kept, r.full, r.unsaved), (2, 1, 0, false));
        let r = picks.add(&["/p/c.svg".into(), "/p/notes.txt".into()]);
        assert_eq!(r.added, 1);
        assert_eq!(picks.list, vec!["/p/c.svg", "/p/a.png", "/p/b.jpg"]);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&file), 0o600);
        assert_eq!(mode(file.parent().unwrap()), 0o700);
        assert_eq!(Picks::load(Some(file.clone())).list, picks.list);
        // Remove and Undo put it back in its place.
        let (at, p, unsaved) = picks.remove("/p/a.png").unwrap();
        assert!(!unsaved);
        assert_eq!(
            Picks::load(Some(file.clone())).list,
            vec!["/p/c.svg", "/p/b.jpg"]
        );
        assert!(picks.restore(at, p));
        assert_eq!(Picks::load(Some(file.clone())).list, picks.list);
        // Full: the rest is left out and said, nothing kept is dropped.
        let many: Vec<String> = (0..MAX_PICKS).map(|i| format!("/p/{i}.png")).collect();
        let r = picks.add(&many);
        assert_eq!(r.added, MAX_PICKS - 3);
        assert_eq!(r.full, 3);
        assert_eq!(picks.list.len(), MAX_PICKS);
        assert!(picks.list.contains(&"/p/c.svg".to_owned()));
        // A hand-edited file: bad lines skipped.
        std::fs::write(&file, "relative.png\n/p/ok.png\n/p/x.txt\n/p/ok.png\n").unwrap();
        assert_eq!(Picks::load(Some(file.clone())).list, vec!["/p/ok.png"]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_missing_file_is_hidden_not_forgotten() {
        let dir = scratch("missing");
        std::fs::create_dir_all(&dir).unwrap();
        let here = dir.join("here.png");
        std::fs::write(&here, b"x").unwrap();
        let here = here.to_string_lossy().into_owned();
        let gone = dir.join("gone.png").to_string_lossy().into_owned();
        let mut picks = Picks::load(None);
        picks.add(&[here.clone(), gone.clone()]);
        assert_eq!(picks.present(), vec![here]);
        assert_eq!(picks.list.len(), 2);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
