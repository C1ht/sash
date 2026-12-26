// SPDX-License-Identifier: Apache-2.0

//! Opening what lies in a folder without ever waiting for it: opening a named pipe
//! blocks until something opens its other end, and a device may do anything. A look at
//! the file first is not enough, as it can be swapped before it is opened. So it is
//! opened without blocking and looked at through the descriptor (O_NONBLOCK does nothing
//! to a regular file's reads).

use std::{
    fs::{File, OpenOptions},
    io::{self, Read},
    os::unix::fs::OpenOptionsExt,
    path::Path,
};

use nix::fcntl::OFlag;

fn open_with(path: &Path, more: OFlag) -> io::Result<File> {
    let flags = OFlag::O_NONBLOCK | OFlag::O_NOCTTY | more;
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits())
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    Ok(file)
}

/// The regular file at `path`, or the one a link there leads to.
pub fn open(path: &Path) -> io::Result<File> {
    open_with(path, OFlag::empty())
}

/// The regular file at `path` itself: a link is refused.
pub fn open_itself(path: &Path) -> io::Result<File> {
    open_with(path, OFlag::O_NOFOLLOW)
}

/// All of a file of at most `most` bytes.
pub fn read(path: &Path, most: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    open(path)?.take(most + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > most {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    Ok(bytes)
}

pub fn read_text(path: &Path, most: u64) -> io::Result<String> {
    String::from_utf8(read(path, most)?).map_err(|_| io::ErrorKind::InvalidData.into())
}

/// Tests only: does `work` on its own thread and fails when it is not done in 20 s, so
/// that something that waits forever is a failed test and holds up nothing else.
#[doc(hidden)]
pub fn in_time<T: Send + 'static>(what: &str, work: impl FnOnce() -> T + Send + 'static) -> T {
    let (done, wait) = std::sync::mpsc::channel();
    let thread = std::thread::spawn(move || done.send(work()));
    match wait.recv_timeout(std::time::Duration::from_secs(20)) {
        Ok(out) => out,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => panic!("{what}: still waiting"),
        // It failed by itself: its own words.
        Err(_) => std::panic::resume_unwind(thread.join().expect_err("it panicked")),
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::symlink, path::PathBuf};

    use nix::{sys::stat::Mode, unistd::mkfifo};

    use super::*;
    use crate::{
        autostart,
        desktop::{DesktopEntry, scan},
        icon::lookup,
        recent_files, user_files, wallpaper,
    };

    /// A folder with a file, a link to it, a pipe under each name something here opens,
    /// and a link to a pipe.
    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sash-plain-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&d);
        fs::create_dir_all(d.join("applications")).unwrap();
        fs::write(d.join("file"), "x").unwrap();
        for p in [
            "pipe",
            "a.png",
            "a.jpg",
            "a.svg",
            "a.desktop",
            "applications/a.desktop",
        ] {
            mkfifo(&d.join(p), Mode::S_IRWXU).unwrap();
        }
        symlink("a.png", d.join("link.png")).unwrap();
        symlink("file", d.join("link")).unwrap();
        d
    }

    #[test]
    fn only_regular_files_are_opened_and_never_waited_for() {
        let d = folder("open");
        let at = d.clone();
        in_time("opening", move || {
            for no in ["pipe", "link.png", "applications", "none"] {
                assert!(open(&at.join(no)).is_err(), "{no}");
                assert!(open_itself(&at.join(no)).is_err(), "{no}");
            }
            assert!(open(Path::new("/dev/null")).is_err());
            // A link to a file is that file, but where links are refused.
            assert_eq!(read_text(&at.join("link"), 1).unwrap(), "x");
            assert!(open_itself(&at.join("link")).is_err());
            let long = read(&at.join("file"), 0).unwrap_err();
            assert_eq!(long.kind(), io::ErrorKind::FileTooLarge);
        });
        fs::remove_dir_all(d).unwrap();
    }

    /// Everything here that reads a file out of a user's folder.
    #[test]
    fn nothing_read_out_of_a_folder_is_waited_for() {
        let d = folder("all");
        for picture in ["a.png", "a.jpg", "a.svg", "link.png"] {
            let p = d.join(picture);
            in_time("a wallpaper", move || {
                let none = Err(wallpaper::WallpaperError::Read);
                assert_eq!(wallpaper::load(&p, (4, 4)), none);
                assert!(wallpaper::load_fitted(&p, 4).is_err());
                assert_eq!(lookup::read_capped(&p, 99), None);
            });
        }
        let at = d.clone();
        in_time("startup apps", move || {
            assert!(autostart::list(Some(&at), std::slice::from_ref(&at), "C").is_empty());
            let entry = "[Desktop Entry]\nType=Application\nName=A\nExec=a\n";
            let real = at.join("applications/b.desktop");
            fs::write(&real, entry).unwrap();
            // A link to an entry still counts, for both.
            symlink(&real, at.join("b.desktop")).unwrap();
            symlink("b.desktop", at.join("applications/c.desktop")).unwrap();
            let found = autostart::list(Some(&at), &[], "C");
            assert_eq!(found.len(), 1);
            let apps: Vec<DesktopEntry> = scan(std::slice::from_ref(&at), "C", &["Sash"]);
            assert_eq!(apps.len(), 2);
            // Its file is a pipe by the time it is turned off.
            fs::remove_file(at.join("b.desktop")).unwrap();
            mkfifo(&at.join("b.desktop"), Mode::S_IRWXU).unwrap();
            assert!(autostart::set_enabled(&at, &found[0], false).is_err());
            assert!(autostart::remove(&at, &found[0]).is_err());
        });
        let at = d.join("pipe");
        in_time("lists", move || {
            assert!(recent_files::load(&at).is_empty());
            assert!(recent_files::defaults_in(&at, "text/plain").is_empty());
            assert!(user_files::read_list(&at).is_err());
            assert!(user_files::set_default(&at, &["text/plain"], "a.desktop").is_err());
        });
        fs::remove_dir_all(d).unwrap();
    }
}
