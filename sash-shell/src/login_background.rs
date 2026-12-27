// SPDX-License-Identifier: Apache-2.0

//! The login screen shows the lock screen's picture (owner, 2026-12-16). The login
//! screen runs as a user of its own and cannot read the user's home, so the shell
//! keeps a copy of the lock screen's picture in a folder outside it:
//! `/var/lib/sash/greeter/<uid>/background.<ext>` (the folder, mode 1777 like /tmp,
//! made once by the owner with sudo; docs/login-screen.md). Nothing is copied when it
//! does not exist.
//!
//! The copy is readable by every local user, as the picture is shown on the login
//! screen anyway. The greeter only takes a picture from a folder named by the user's
//! id and owned by that id, so another user cannot put a picture under someone
//! else's name. Paths are never logged.
//!
//! What is kept is the picture as the lock screen draws it (mockup 46): the file
//! itself when the lock screen shows it as it is, else the drawn pixels (a blurred
//! picture or a plain colour) as a PNG at the lock screen's size (`share_pixels`). The
//! shell makes them, not the greeter: the greeter has no settings to know the blur or
//! the colour from, a colour has no file, and a copy of the sharp picture would show
//! other local users more than the login screen does.

use std::{
    fs,
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

/// The shared folder.
pub const DIR: &str = "/var/lib/sash/greeter";

/// Where this shell shares: DIR, only when sash-wm runs the session (`own_session`, its
/// SASH_OWN_SESSION). A shell in a window, or the real one started by a test, has settings
/// of its own: it would replace the user's look and picture, or take them away (as seen on
/// 2026-12-24: the test suite had run since the last login).
pub fn dir_for(own_session: Option<&std::ffi::OsStr>) -> Option<PathBuf> {
    own_session.is_some_and(|v| v == "1").then(|| DIR.into())
}

/// The largest picture the login screen reads, in bytes and by its longer side: enough
/// for a camera's, or an 8K screen's. It decodes the picture before anyone can log in, and
/// any local user can put one there. The shell shares a smaller copy of a larger one.
pub const MAX_BYTES: u64 = 32 * 1024 * 1024;
pub const MAX_SIDE: u32 = 8192;
/// The longer side of the smaller copy shared instead of a picture over those.
const FITTED_SIDE: u32 = 3840;

/// The picture kinds the wallpaper loader reads.
const KINDS: [&str; 4] = ["png", "jpg", "jpeg", "svg"];

/// The id of the user running this process.
pub fn own_uid() -> Option<u32> {
    fs::metadata("/proc/self").ok().map(|m| m.uid())
}

fn kind(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?.to_ascii_lowercase();
    KINDS.iter().copied().find(|k| *k == ext)
}

/// Keeps `source` (empty: none) as `uid`'s login picture under `dir`. Does nothing when
/// `dir` is missing.
pub fn share(dir: &Path, uid: u32, source: &Path) -> io::Result<()> {
    let Some(mine) = own_folder(dir, uid)? else {
        return Ok(());
    };
    let kind = if source.as_os_str().is_empty() {
        None
    } else {
        kind(source)
    };
    if let Some(kind) = kind {
        let meta = fs::metadata(source)?;
        if !meta.is_file() || meta.len() > sash_ui::wallpaper::MAX_FILE {
            return Err(io::Error::other("not a picture that can be shared"));
        }
        let bytes = sash_ui::plain::read(source, sash_ui::wallpaper::MAX_FILE)?;
        let side = sash_ui::wallpaper::raster_size(&bytes).map_or(0, |(w, h)| w.max(h));
        if bytes.len() as u64 > MAX_BYTES || side > MAX_SIDE {
            drop(bytes);
            let (pixels, size) = sash_ui::wallpaper::load_fitted(source, FITTED_SIDE)
                .map_err(|_| io::Error::other("the picture did not decode"))?;
            return share_pixels(dir, uid, &pixels, size);
        }
        keep(&mine, &bytes, kind)?;
    }
    only(&mine, kind)
}

/// Keeps `rgba` (the lock screen's picture as drawn: blurred, or a plain colour; opaque,
/// at `size`) as `uid`'s login picture under `dir`, a PNG. The login screen draws it
/// as it is, so it matches the lock screen pixel for pixel on a screen of the same size,
/// and a blurred picture is all another user could read of it.
pub fn share_pixels(dir: &Path, uid: u32, rgba: &[u8], size: (u32, u32)) -> io::Result<()> {
    let Some(mine) = own_folder(dir, uid)? else {
        return Ok(());
    };
    let bytes = sash_ui::wallpaper::encode_png(rgba, size)
        .ok_or_else(|| io::Error::other("the picture did not encode"))?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(io::Error::other("the picture is too large to share"));
    }
    keep(&mine, &bytes, "png")?;
    only(&mine, Some("png"))
}

/// `uid`'s own folder under `dir` (made when missing; refused when it is not the
/// user's own); None when `dir` is missing.
pub(crate) fn own_folder(dir: &Path, uid: u32) -> io::Result<Option<PathBuf>> {
    if !dir.is_dir() {
        return Ok(None);
    }
    let mine = dir.join(uid.to_string());
    match fs::symlink_metadata(&mine) {
        Ok(m) if m.is_dir() && m.uid() == uid => {}
        Ok(_) => return Err(io::Error::other("the folder is not the user's own")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            // The layout and the picture are shared on threads of their own.
            match fs::create_dir(&mine) {
                Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
                _ => {}
            }
            fs::set_permissions(&mine, fs::Permissions::from_mode(0o755))?;
        }
        Err(e) => return Err(e),
    }
    Ok(Some(mine))
}

/// Writes `bytes` as `mine`/background.`kind` (through a file in the user's own folder,
/// renamed into place).
fn keep(mine: &Path, bytes: &[u8], kind: &str) -> io::Result<()> {
    write(mine, bytes, &format!("background.{kind}"))
}

/// Writes `name` in the user's folder, 0644, through a temporary file of its own.
pub(crate) fn write(mine: &Path, bytes: &[u8], name: &str) -> io::Result<()> {
    let tmp = mine.join(format!(".{name}.tmp"));
    {
        let mut file = fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o644)
            .open(&tmp)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644))?;
    fs::rename(&tmp, mine.join(name))
}

/// Only one picture: the others go.
fn only(mine: &Path, kind: Option<&str>) -> io::Result<()> {
    for k in KINDS {
        if Some(k) != kind {
            match fs::remove_file(mine.join(format!("background.{k}"))) {
                Ok(()) => {}
                Err(e) if e.kind() == io::ErrorKind::NotFound => {}
                Err(e) => return Err(e),
            }
        }
    }
    Ok(())
}

/// A shared picture as read: its file's name (which says its kind) and its bytes.
pub struct Shared {
    pub name: String,
    bytes: Vec<u8>,
}

impl Shared {
    /// Cover-fitted to `size`, premultiplied RGBA; None when it is no picture that is
    /// taken here.
    pub fn draw(&self, size: (u32, u32)) -> Option<Vec<u8>> {
        sash_ui::wallpaper::cover_named(&self.bytes, &self.name, size, MAX_SIDE).ok()
    }
}

/// `uid`'s login picture under `dir`, if there is one the greeter may trust (`read`).
pub fn find(dir: &Path, uid: u32) -> Option<Shared> {
    KINDS.iter().find_map(|k| {
        let name = format!("background.{k}");
        let bytes = read(dir, uid, &name, MAX_BYTES)?;
        Some(Shared { name, bytes })
    })
}

/// Why `find` gave nothing, or `Shared::draw` made nothing of it: for the login screen's
/// log, so fixed words. Looked at again, so it may differ if the file changed just now.
pub fn why_none(dir: &Path, uid: u32) -> &'static str {
    let gone = |e: &io::Error| e.kind() == io::ErrorKind::NotFound;
    match fs::symlink_metadata(dir.join(uid.to_string())) {
        Err(e) if gone(&e) => return "the user shares nothing",
        Err(_) => return "the user's folder cannot be looked at",
        Ok(m) if !own_folder_only(&m, uid) => return "the user's folder is not only theirs",
        Ok(_) => {}
    }
    let mut why = "the user shares no picture";
    for kind in KINDS {
        let name = format!("background.{kind}");
        match fs::symlink_metadata(dir.join(uid.to_string()).join(&name)) {
            Err(e) if gone(&e) => {}
            Err(_) => why = "the shared picture cannot be looked at",
            Ok(m) if m.is_file() && m.len() > MAX_BYTES => why = "the shared picture is too large",
            Ok(m) if !own_file(&m, uid, MAX_BYTES) => {
                why = "the shared picture is not a file only the user can write";
            }
            Ok(_) if read(dir, uid, &name, MAX_BYTES).is_none() => {
                why = "the shared picture cannot be read";
            }
            // What `find` takes.
            Ok(_) => return "the shared picture does not decode",
        }
    }
    why
}

fn own_folder_only(m: &fs::Metadata, uid: u32) -> bool {
    m.is_dir() && m.uid() == uid && m.mode() & 0o022 == 0
}

/// The file `name` in `uid`'s folder: a regular one of at most `max` bytes, the user's
/// own, writable by nobody else, in a folder of which the same is true. What counts is
/// what was opened: a link is not followed, and a pipe put there a moment before is not
/// waited for.
pub(crate) fn read(dir: &Path, uid: u32, name: &str, max: u64) -> Option<Vec<u8>> {
    let path = trusted(dir, uid, name, max)?;
    let file = sash_ui::plain::open_itself(&path).ok()?;
    let m = file.metadata().ok()?;
    if !own_file(&m, uid, max) {
        return None;
    }
    let mut bytes = Vec::new();
    file.take(max + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}

fn own_file(m: &fs::Metadata, uid: u32, max: u64) -> bool {
    m.is_file() && m.uid() == uid && m.mode() & 0o022 == 0 && m.len() <= max
}

/// The path of `name` in `uid`'s folder, when both look as `read` wants them. Before the
/// open, as opening some things (a device) does something already.
fn trusted(dir: &Path, uid: u32, name: &str, max: u64) -> Option<PathBuf> {
    let mine = dir.join(uid.to_string());
    let m = fs::symlink_metadata(&mine).ok()?;
    if !own_folder_only(&m, uid) {
        return None;
    }
    let path = mine.join(name);
    let m = fs::symlink_metadata(&path).ok()?;
    own_file(&m, uid, max).then_some(path)
}

/// A layout and its variant (xkb names; both empty: the system's).
pub type Keyboard = (String, String);

/// The keyboard layout's file in the user's folder: the layout and the variant, a line
/// each (owner, 2026-12-22: a password is typed with the user's own layout).
const KEYBOARD: &str = "keyboard";

/// An xkb name as sash-wm takes it (settings.rs).
pub(crate) fn xkb_name(name: &str) -> bool {
    name.len() <= 64
        && name
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '_' | ',' | '-'))
}

/// Shares the user's keyboard layout with the login screen; an empty layout takes it
/// away. On a thread of its own (it is synced); the newest of several is what stays.
pub fn share_keyboard_later(dir: PathBuf, uid: u32, keyboard: Keyboard) {
    static NEXT: Mutex<Option<Keyboard>> = Mutex::new(None);
    static WRITING: Mutex<()> = Mutex::new(());
    *NEXT.lock().unwrap_or_else(PoisonError::into_inner) = Some(keyboard);
    std::thread::spawn(move || {
        let _one = WRITING.lock().unwrap_or_else(PoisonError::into_inner);
        let next = NEXT.lock().unwrap_or_else(PoisonError::into_inner).take();
        if let Some(keyboard) = next
            && let Err(err) = share_keyboard(&dir, uid, &keyboard)
        {
            eprintln!(
                "sash-shell: the login screen's keyboard layout was not shared ({})",
                err.kind()
            );
        }
    });
}

fn share_keyboard(dir: &Path, uid: u32, (layout, variant): &Keyboard) -> io::Result<()> {
    let Some(mine) = own_folder(dir, uid)? else {
        return Ok(());
    };
    let path = mine.join(KEYBOARD);
    if layout.is_empty() {
        return match fs::remove_file(&path) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    write(
        &mine,
        &format!("{layout}\n{variant}\n").into_bytes(),
        KEYBOARD,
    )
}

/// User `uid`'s keyboard layout, by `find`'s rules; None when there is none to trust.
pub fn find_keyboard(dir: &Path, uid: u32) -> Option<Keyboard> {
    let text = String::from_utf8(read(dir, uid, KEYBOARD, 256)?).ok()?;
    let mut lines = text.lines();
    let keyboard = (
        lines.next()?.to_owned(),
        lines.next().unwrap_or_default().to_owned(),
    );
    (!keyboard.0.is_empty() && xkb_name(&keyboard.0) && xkb_name(&keyboard.1)).then_some(keyboard)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "sash-login-background-{}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn a_picture_is_shared_and_found_and_replaced() {
        let root = temp("share");
        let shared = root.join("greeter");
        fs::create_dir(&shared).unwrap();
        let uid = own_uid().unwrap();
        let png = root.join("a.PNG");
        fs::write(&png, b"png bytes").unwrap();
        share(&shared, uid, &png).unwrap();
        let found = find(&shared, uid).expect("found");
        assert_eq!(found.name, "background.png");
        assert_eq!(found.bytes, b"png bytes");
        let file = shared.join(uid.to_string()).join(&found.name);
        assert_eq!(fs::metadata(file).unwrap().mode() & 0o777, 0o644);

        let jpg = root.join("b.jpg");
        fs::write(&jpg, b"jpeg bytes").unwrap();
        share(&shared, uid, &jpg).unwrap();
        let found = find(&shared, uid).expect("found");
        assert_eq!(found.name, "background.jpg");
        assert!(!shared.join(uid.to_string()).join("background.png").exists());

        // None: the picture goes.
        share(&shared, uid, Path::new("")).unwrap();
        assert!(find(&shared, uid).is_none());
        let _ = fs::remove_dir_all(&root);
    }

    /// Only the session's own shell shares: the tests start the real program too, and a
    /// shell in a window is not the one that locks this screen.
    #[test]
    fn only_the_sessions_shell_shares() {
        assert_eq!(dir_for(Some("1".as_ref())), Some(DIR.into()));
        for no in [None, Some(""), Some("0"), Some("yes")] {
            assert_eq!(dir_for(no.map(AsRef::as_ref)), None, "{no:?}");
        }
        // And main asks: DIR itself is not named there.
        let main = include_str!("main.rs");
        assert_eq!(main.matches("with_login_background(").count(), 1);
        assert_eq!(main.matches("login_background::dir_for(").count(), 1);
        assert!(!main.contains("login_background::DIR"));
    }

    /// The installed default wallpapers are named by the programs only: no test depends on
    /// what this computer has installed.
    #[test]
    fn only_the_programs_name_the_default_wallpaper() {
        for main in [include_str!("main.rs"), include_str!("greeter_main.rs")] {
            assert_eq!(main.matches("wallpaper::Defaults::installed()").count(), 1);
        }
    }

    /// Each way to have no picture has its words.
    #[test]
    fn why_there_is_no_picture() {
        let root = temp("why");
        let uid = own_uid().unwrap();
        let mine = root.join(uid.to_string());
        let why = |uid| {
            assert!(find(&root, uid).is_none());
            why_none(&root, uid)
        };
        let mode = |p: &Path, m| fs::set_permissions(p, fs::Permissions::from_mode(m)).unwrap();
        assert_eq!(why(uid), "the user shares nothing");
        fs::create_dir(&mine).unwrap();
        mode(&mine, 0o775);
        assert_eq!(why(uid), "the user's folder is not only theirs");
        mode(&mine, 0o755);
        assert_eq!(why(uid), "the user shares no picture");
        let picture = mine.join("background.jpg");
        fs::write(&picture, b"no picture").unwrap();
        mode(&picture, 0o664);
        assert_eq!(
            why(uid),
            "the shared picture is not a file only the user can write"
        );
        mode(&picture, 0o200);
        assert_eq!(why(uid), "the shared picture cannot be read");
        mode(&picture, 0o644);
        let shared = find(&root, uid).unwrap();
        assert!(shared.draw((8, 8)).is_none());
        assert_eq!(why_none(&root, uid), "the shared picture does not decode");
        fs::OpenOptions::new()
            .write(true)
            .open(&picture)
            .unwrap()
            .set_len(MAX_BYTES + 1)
            .unwrap();
        assert_eq!(why(uid), "the shared picture is too large");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_keyboard_layout_is_shared_found_and_taken_away() {
        let root = temp("keyboard");
        let shared = root.join("greeter");
        fs::create_dir(&shared).unwrap();
        let uid = own_uid().unwrap();
        let keyboard = |l: &str, v: &str| (l.to_owned(), v.to_owned());
        share_keyboard(&shared, uid, &keyboard("dk", "nodeadkeys")).unwrap();
        assert_eq!(
            find_keyboard(&shared, uid),
            Some(keyboard("dk", "nodeadkeys"))
        );
        assert!(find(&shared, uid).is_none(), "no picture");
        share_keyboard(&shared, uid, &keyboard("us", "")).unwrap();
        assert_eq!(find_keyboard(&shared, uid), Some(keyboard("us", "")));
        let file = shared.join(uid.to_string()).join(KEYBOARD);
        for bad in ["", "\n", "../x\n", "dk\nx y\n", "DK\n", &"a".repeat(300)] {
            fs::write(&file, bad).unwrap();
            assert_eq!(find_keyboard(&shared, uid), None, "{bad:?}");
        }
        share_keyboard(&shared, uid, &keyboard("", "")).unwrap();
        assert!(!file.exists());
        share_keyboard(&shared, uid, &keyboard("", "")).unwrap();
        // Nothing without the shared folder.
        share_keyboard(&root.join("missing"), uid, &keyboard("dk", "")).unwrap();
        assert!(!root.join("missing").exists());
        let _ = fs::remove_dir_all(&root);
    }

    /// A picture too large for the login screen is shared as a smaller copy, and one put
    /// there anyway is not decoded.
    #[test]
    fn large_pictures() {
        let root = temp("large");
        let shared = root.join("greeter");
        fs::create_dir(&shared).unwrap();
        let uid = own_uid().unwrap();
        let wide = (MAX_SIDE + 8, 4);
        let grey = [90, 90, 90, 255].repeat((wide.0 * wide.1) as usize);
        let png = sash_ui::wallpaper::encode_png(&grey, wide).unwrap();
        let source = root.join("wide.png");
        fs::write(&source, &png).unwrap();
        share(&shared, uid, &source).unwrap();
        let found = find(&shared, uid).expect("a copy");
        let size = sash_ui::wallpaper::raster_size(&found.bytes);
        assert_eq!(size, Some((FITTED_SIDE, 2)));
        assert_eq!(found.draw((4, 4)).unwrap()[..4], [90, 90, 90, 255]);
        let file = shared.join(uid.to_string()).join("background.png");
        fs::write(&file, &png).unwrap();
        assert!(find(&shared, uid).unwrap().draw((4, 4)).is_none(), "sides");
        // Over the size in bytes (a file with nothing in it on the disk).
        let long = fs::OpenOptions::new().write(true).open(&file).unwrap();
        long.set_len(MAX_BYTES + 1).unwrap();
        assert!(find(&shared, uid).is_none(), "bytes");
        let _ = fs::remove_dir_all(&root);
    }

    /// What another user may put in place of their picture or keyboard: a pipe (which
    /// would keep an open waiting for ever), a link, someone else's file. Nobody waits,
    /// and nothing of it is read; also when it is swapped in between check and open.
    #[test]
    fn nothing_odd_is_opened_or_waited_for() {
        let root = temp("odd");
        let shared = root.join("greeter");
        fs::create_dir(&shared).unwrap();
        let uid = own_uid().unwrap();
        let mine = shared.join(uid.to_string());
        fs::create_dir(&mine).unwrap();
        fs::set_permissions(&mine, fs::Permissions::from_mode(0o755)).unwrap();
        let none = || find(&shared, uid).is_none() && find_keyboard(&shared, uid).is_none();
        for name in ["background.png", KEYBOARD] {
            let path = mine.join(name);
            nix::unistd::mkfifo(&path, nix::sys::stat::Mode::from_bits_truncate(0o644)).unwrap();
            assert!(none(), "a pipe as {name}");
            fs::remove_file(&path).unwrap();
            // Root's, readable by everyone: the wrong owner behind a link, and by itself.
            std::os::unix::fs::symlink("/etc/passwd", &path).unwrap();
            assert!(none(), "a link as {name}");
            fs::remove_file(&path).unwrap();
        }
        if uid != 0 {
            let m = fs::metadata("/etc/passwd").unwrap();
            assert!(!own_file(&m, uid, MAX_BYTES), "someone else's file");
        }
        // Swapped while it is read, over and over: always the good one or nothing.
        let path = mine.join(KEYBOARD);
        let (tx, rx) = std::sync::mpsc::channel();
        let (dir, swapped) = (shared.clone(), path.clone());
        let reader = std::thread::spawn(move || {
            for _ in 0..2000 {
                let found = find_keyboard(&dir, uid);
                assert!(found.is_none_or(|k| k == ("dk".to_owned(), String::new())));
            }
            tx.send(()).unwrap();
        });
        let (good, pipe) = (mine.join("good"), mine.join("pipe"));
        nix::unistd::mkfifo(&pipe, nix::sys::stat::Mode::from_bits_truncate(0o644)).unwrap();
        fs::write(&good, "dk\n\n").unwrap();
        fs::set_permissions(&good, fs::Permissions::from_mode(0o644)).unwrap();
        let end = std::time::Instant::now() + std::time::Duration::from_secs(20);
        while rx.try_recv().is_err() {
            assert!(std::time::Instant::now() < end, "it waits on the pipe");
            for from in [&good, &pipe] {
                let next = mine.join("next");
                fs::hard_link(from, &next).unwrap();
                fs::rename(&next, &swapped).unwrap();
                // Renaming one name of a file over another of the same does nothing.
                let _ = fs::remove_file(&next);
            }
        }
        reader.join().unwrap();
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn nothing_without_the_folder_and_nothing_untrusted() {
        let root = temp("untrusted");
        let uid = own_uid().unwrap();
        let png = root.join("a.png");
        fs::write(&png, b"x").unwrap();
        // No shared folder: nothing is made.
        share(&root.join("missing"), uid, &png).unwrap();
        assert!(!root.join("missing").exists());
        // Not a picture kind: nothing kept.
        let shared = root.join("greeter");
        fs::create_dir(&shared).unwrap();
        let txt = root.join("a.txt");
        fs::write(&txt, b"x").unwrap();
        share(&shared, uid, &txt).unwrap();
        assert!(find(&shared, uid).is_none());
        // Another id's folder name: not found for that id (owned by us, not them).
        let other = uid.wrapping_add(1);
        fs::create_dir(shared.join(other.to_string())).unwrap();
        fs::copy(&png, shared.join(other.to_string()).join("background.png")).unwrap();
        assert!(find(&shared, other).is_none());
        // A symbolic link instead of a file: refused.
        share(&shared, uid, &png).unwrap();
        let mine = shared.join(uid.to_string());
        fs::remove_file(mine.join("background.png")).unwrap();
        std::os::unix::fs::symlink(&png, mine.join("background.png")).unwrap();
        assert!(find(&shared, uid).is_none());
        // A folder others can write: refused.
        fs::remove_file(mine.join("background.png")).unwrap();
        share(&shared, uid, &png).unwrap();
        fs::set_permissions(&mine, fs::Permissions::from_mode(0o777)).unwrap();
        assert!(find(&shared, uid).is_none());
        let _ = fs::remove_dir_all(&root);
    }
}
