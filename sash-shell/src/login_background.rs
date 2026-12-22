// SPDX-License-Identifier: Apache-2.0

//! The login screen shows the lock screen's picture (owner, 2026-12-16). The login
//! screen runs as greetd's own user and cannot read the user's home, so the shell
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
    io::{self, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
    sync::{Mutex, PoisonError},
};

/// The shared folder.
pub const DIR: &str = "/var/lib/sash/greeter";

/// The largest picture copied (the wallpaper loader refuses bigger ones anyway).
pub const MAX_BYTES: u64 = 64 * 1024 * 1024;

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
        if !meta.is_file() || meta.len() > MAX_BYTES {
            return Err(io::Error::other("not a picture that can be shared"));
        }
        keep(&mine, &fs::read(source)?, kind)?;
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
fn own_folder(dir: &Path, uid: u32) -> io::Result<Option<PathBuf>> {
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
fn write(mine: &Path, bytes: &[u8], name: &str) -> io::Result<()> {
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

/// `uid`'s login picture under `dir`, if there is one the greeter may trust: the
/// folder and the file belong to `uid`, are not symbolic links, and nobody else can
/// write them.
pub fn find(dir: &Path, uid: u32) -> Option<PathBuf> {
    KINDS
        .iter()
        .find_map(|k| trusted(dir, uid, &format!("background.{k}"), MAX_BYTES))
}

/// `name` in `uid`'s folder, when both are that user's own, nobody else may write them,
/// and the file is a regular one of at most `max` bytes.
fn trusted(dir: &Path, uid: u32, name: &str, max: u64) -> Option<PathBuf> {
    let mine = dir.join(uid.to_string());
    let m = fs::symlink_metadata(&mine).ok()?;
    if !m.is_dir() || m.uid() != uid || m.mode() & 0o022 != 0 {
        return None;
    }
    let path = mine.join(name);
    let m = fs::symlink_metadata(&path).ok()?;
    (m.is_file() && m.uid() == uid && m.mode() & 0o022 == 0 && m.len() <= max).then_some(path)
}

/// A layout and its variant (xkb names; both empty: the system's).
pub type Keyboard = (String, String);

/// The keyboard layout's file in the user's folder: the layout and the variant, a line
/// each (owner, 2026-12-22: a password is typed with the user's own layout).
const KEYBOARD: &str = "keyboard";

/// An xkb name as sash-wm takes it (settings.rs).
fn xkb_name(name: &str) -> bool {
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
    let path = trusted(dir, uid, KEYBOARD, 256)?;
    let text = fs::read_to_string(path).ok()?;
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
        assert_eq!(found.file_name().unwrap(), "background.png");
        assert_eq!(fs::read(&found).unwrap(), b"png bytes");
        assert_eq!(fs::metadata(&found).unwrap().mode() & 0o777, 0o644);

        let jpg = root.join("b.jpg");
        fs::write(&jpg, b"jpeg bytes").unwrap();
        share(&shared, uid, &jpg).unwrap();
        let found = find(&shared, uid).expect("found");
        assert_eq!(found.file_name().unwrap(), "background.jpg");
        assert!(!shared.join(uid.to_string()).join("background.png").exists());

        // None: the picture goes.
        share(&shared, uid, Path::new("")).unwrap();
        assert_eq!(find(&shared, uid), None);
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
        assert_eq!(find(&shared, uid), None, "no picture");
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
        assert_eq!(find(&shared, uid), None);
        // Another id's folder name: not found for that id (owned by us, not them).
        let other = uid.wrapping_add(1);
        fs::create_dir(shared.join(other.to_string())).unwrap();
        fs::copy(&png, shared.join(other.to_string()).join("background.png")).unwrap();
        assert_eq!(find(&shared, other), None);
        // A symbolic link instead of a file: refused.
        share(&shared, uid, &png).unwrap();
        let mine = shared.join(uid.to_string());
        fs::remove_file(mine.join("background.png")).unwrap();
        std::os::unix::fs::symlink(&png, mine.join("background.png")).unwrap();
        assert_eq!(find(&shared, uid), None);
        // A folder others can write: refused.
        fs::remove_file(mine.join("background.png")).unwrap();
        share(&shared, uid, &png).unwrap();
        fs::set_permissions(&mine, fs::Permissions::from_mode(0o777)).unwrap();
        assert_eq!(find(&shared, uid), None);
        let _ = fs::remove_dir_all(&root);
    }
}
