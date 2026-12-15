// SPDX-License-Identifier: Apache-2.0

//! Finding desktop files on disk: the XDG data directories and the walk over
//! `<dir>/applications`.

use std::collections::HashSet;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::ini::Locale;
use super::{DesktopEntry, MAX_ENTRIES, MAX_FILE_BYTES, MAX_SCAN_DEPTH, ParseError, parse_with};

/// The XDG Base Directory list for applications: `$XDG_DATA_HOME` (default
/// `~/.local/share`), then `$XDG_DATA_DIRS` (default `/usr/local/share:/usr/share`).
/// Empty values count as unset; relative paths are ignored.
pub fn data_dirs(
    xdg_data_home: Option<&str>,
    home: Option<&str>,
    xdg_data_dirs: Option<&str>,
) -> Vec<PathBuf> {
    let absolute = |s: &str| !s.is_empty() && s.starts_with('/');
    let mut out = Vec::new();
    match xdg_data_home.filter(|s| !s.is_empty()) {
        Some(h) if absolute(h) => out.push(PathBuf::from(h)),
        Some(_) => {}
        None => {
            if let Some(h) = home.filter(|h| absolute(h)) {
                out.push(Path::new(h).join(".local/share"));
            }
        }
    }
    let dirs = xdg_data_dirs
        .filter(|s| !s.is_empty())
        .unwrap_or("/usr/local/share:/usr/share");
    out.extend(dirs.split(':').filter(|d| absolute(d)).map(PathBuf::from));
    out
}

/// The system's Flatpak installation (root-owned; owner, 2026-12-14, CLAUDE.md
/// "Software").
pub const FLATPAK_SYSTEM: &str = "/var/lib/flatpak";

/// The user's Flatpak installation, `<data home>/flatpak` (the user's own files).
pub fn flatpak_user(data_home: &Path) -> PathBuf {
    data_home.join("flatpak")
}

/// The data home as the Base Directory spec defines it: `$XDG_DATA_HOME` when absolute,
/// else `~/.local/share`.
pub fn data_home(xdg_data_home: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
    let absolute = |s: &&str| s.starts_with('/');
    match xdg_data_home.filter(|s| !s.is_empty()) {
        Some(h) => Some(h).filter(absolute).map(PathBuf::from),
        None => home
            .filter(absolute)
            .map(|h| Path::new(h).join(".local/share")),
    }
}

/// `$XDG_CACHE_HOME`, else `~/.cache`; only absolute paths count (as [`data_home`]).
pub fn cache_home(xdg_cache_home: Option<&str>, home: Option<&str>) -> Option<PathBuf> {
    let absolute = |s: &&str| s.starts_with('/');
    match xdg_cache_home.filter(|s| !s.is_empty()) {
        Some(h) => Some(h).filter(absolute).map(PathBuf::from),
        None => home.filter(absolute).map(|h| Path::new(h).join(".cache")),
    }
}

/// Where Software keeps what it fetched (ratings and screenshots): Settings deletes it
/// when `software.online` is turned off, Software when it starts with it off.
pub fn software_cache(cache_home: &Path) -> PathBuf {
    cache_home.join("sash/software")
}

/// The session's [`software_cache`], from the environment.
pub fn session_software_cache() -> Option<PathBuf> {
    let var = |k: &str| std::env::var(k).ok();
    cache_home(var("XDG_CACHE_HOME").as_deref(), var("HOME").as_deref()).map(|c| software_cache(&c))
}

/// Where the Calculator keeps the currency rates it fetched (owner, 2026-12-15):
/// Settings deletes it when `calculator.online` is turned off, the Calculator when it
/// starts with it off.
pub fn calculator_cache(cache_home: &Path) -> PathBuf {
    cache_home.join("sash/calculator")
}

/// The session's [`calculator_cache`], from the environment.
pub fn session_calculator_cache() -> Option<PathBuf> {
    let var = |k: &str| std::env::var(k).ok();
    cache_home(var("XDG_CACHE_HOME").as_deref(), var("HOME").as_deref())
        .map(|c| calculator_cache(&c))
}

/// `dirs` followed by the two Flatpak export folders (the user's, then the system's),
/// each once: where installed Flatpak apps put their desktop files and icons. Last, so
/// an app from Flatpak never hides a desktop file of the same id from the system.
pub fn with_flatpak(mut dirs: Vec<PathBuf>, data_home: Option<&Path>) -> Vec<PathBuf> {
    let exports = data_home
        .map(flatpak_user)
        .into_iter()
        .chain([PathBuf::from(FLATPAK_SYSTEM)])
        .map(|install| install.join("exports/share"));
    for dir in exports {
        if !dirs.contains(&dir) {
            dirs.push(dir);
        }
    }
    dirs
}

/// When each `<dir>/applications` last changed (None: missing): a rescan is needed when
/// this differs (an app installed or removed adds or removes a file there; changes in
/// its subfolders only are not seen, a known limit).
pub fn stamp(dirs: &[PathBuf]) -> Vec<Option<std::time::SystemTime>> {
    dirs.iter()
        .map(|d| {
            fs::metadata(d.join("applications"))
                .and_then(|m| m.modified())
                .ok()
        })
        .collect()
}

struct Scanner<'a> {
    locale: Locale,
    desktop: &'a [&'a str],
    seen: HashSet<String>,
    out: Vec<DesktopEntry>,
}

/// All application entries under `<dir>/applications` for each directory, earlier
/// directories first. The first file with an id wins, also when it is Hidden (which then
/// removes the id). Hidden entries and entries not shown in `current_desktop` are left
/// out; NoDisplay entries are kept and flagged. Unreadable or invalid files are skipped.
pub fn scan(dirs: &[PathBuf], locale: &str, current_desktop: &[&str]) -> Vec<DesktopEntry> {
    let mut s = Scanner {
        locale: Locale::parse(locale),
        desktop: current_desktop,
        seen: HashSet::new(),
        out: Vec::new(),
    };
    for dir in dirs {
        let root = dir.join("applications");
        let Ok(canon) = fs::canonicalize(&root) else {
            continue;
        };
        let mut visited = HashSet::from([canon]);
        s.walk(&root, &root, 0, &mut visited);
    }
    s.out
}

impl Scanner<'_> {
    fn walk(&mut self, root: &Path, dir: &Path, depth: usize, visited: &mut HashSet<PathBuf>) {
        let Ok(rd) = fs::read_dir(dir) else { return };
        let mut paths: Vec<PathBuf> = rd.filter_map(|e| e.ok().map(|e| e.path())).collect();
        paths.sort();
        for path in paths {
            if self.out.len() >= MAX_ENTRIES {
                return;
            }
            // Metadata follows symlinks, so a link to a directory is walked once.
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if meta.is_dir() {
                if depth >= MAX_SCAN_DEPTH {
                    continue;
                }
                if let Ok(c) = fs::canonicalize(&path)
                    && visited.insert(c)
                {
                    self.walk(root, &path, depth + 1, visited);
                }
            } else if meta.is_file() && path.extension().is_some_and(|e| e == "desktop") {
                self.file(root, &path, meta.len());
            }
        }
    }

    fn file(&mut self, root: &Path, path: &Path, len: u64) {
        let Some(id) = desktop_id(root, path) else {
            return;
        };
        if self.seen.contains(&id) || len > MAX_FILE_BYTES as u64 {
            return;
        }
        let mut bytes = Vec::new();
        let read = fs::File::open(path)
            .and_then(|f| f.take(MAX_FILE_BYTES as u64 + 1).read_to_end(&mut bytes));
        if read.is_err() {
            return;
        }
        match parse_with(&bytes, &id, &self.locale, Some(path)) {
            Ok(entry) => {
                self.seen.insert(id);
                if !entry.hidden && entry.shown_in(self.desktop) {
                    self.out.push(entry);
                }
            }
            Err(ParseError::Hidden) => {
                self.seen.insert(id);
            }
            Err(_) => {}
        }
    }
}

/// The path below `applications/` with `/` replaced by `-`.
fn desktop_id(root: &Path, path: &Path) -> Option<String> {
    let rel = path.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = rel.components().map(|c| c.as_os_str().to_str()).collect();
    Some(parts?.join("-"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Temp(PathBuf);
    impl Temp {
        fn new() -> Self {
            static N: AtomicUsize = AtomicUsize::new(0);
            let p = std::env::temp_dir().join(format!(
                "sash-shell-test-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn write(&self, rel: &str, text: &str) {
            let p = self.0.join("applications").join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, text).unwrap();
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn app(name: &str, extra: &str) -> String {
        format!("[Desktop Entry]\nType=Application\nName={name}\nExec=p\n{extra}")
    }

    fn names(v: &[DesktopEntry]) -> Vec<(String, String)> {
        v.iter()
            .map(|e| (e.id.clone(), e.name_raw.clone()))
            .collect()
    }

    fn pair(id: &str, name: &str) -> (String, String) {
        (id.to_owned(), name.to_owned())
    }

    #[test]
    fn data_dirs_defaults() {
        let d = |a, b, c| data_dirs(a, b, c);
        let p = |l: &[&str]| l.iter().map(PathBuf::from).collect::<Vec<_>>();
        assert_eq!(
            d(None, Some("/home/u"), None),
            p(&["/home/u/.local/share", "/usr/local/share", "/usr/share"])
        );
        assert_eq!(
            d(Some(""), Some("/home/u"), Some("")),
            p(&["/home/u/.local/share", "/usr/local/share", "/usr/share"])
        );
        assert_eq!(
            d(Some("/h"), Some("/home/u"), Some("/a:rel:/b::")),
            p(&["/h", "/a", "/b"])
        );
        assert_eq!(
            d(Some("rel"), Some("/home/u"), None),
            p(&["/usr/local/share", "/usr/share"])
        );
        assert_eq!(d(None, None, None), p(&["/usr/local/share", "/usr/share"]));
        assert_eq!(
            d(None, Some("rel"), None),
            p(&["/usr/local/share", "/usr/share"])
        );
    }

    #[test]
    fn shadowing_hidden_and_filters() {
        let a = Temp::new();
        let b = Temp::new();
        a.write("one.desktop", &app("A-one", ""));
        b.write("one.desktop", &app("B-one", ""));
        b.write("two.desktop", &app("B-two", ""));
        a.write("gone.desktop", &app("A-gone", "Hidden=true\n"));
        b.write("gone.desktop", &app("B-gone", ""));
        a.write(
            "stub.desktop",
            "[Desktop Entry]\nType=Application\nHidden=true\n",
        );
        b.write("stub.desktop", &app("B-stub", ""));
        b.write("nodisp.desktop", &app("ND", "NoDisplay=true\n"));
        b.write("broken.desktop", "garbage");
        b.write("readme.txt", "x");
        b.write(
            "link.desktop",
            "[Desktop Entry]\nType=Link\nName=l\nURL=x\n",
        );
        let got = scan(
            &[a.0.clone(), b.0.clone(), a.0.join("missing")],
            "C",
            &["Sash"],
        );
        let mut n = names(&got);
        n.sort();
        assert_eq!(
            n,
            [
                pair("nodisp.desktop", "ND"),
                pair("one.desktop", "A-one"),
                pair("two.desktop", "B-two")
            ]
        );
        assert!(
            got.iter()
                .find(|e| e.id == "nodisp.desktop")
                .unwrap()
                .no_display
        );
    }

    #[test]
    fn show_in_rules() {
        let t = Temp::new();
        t.write("only.desktop", &app("only", "OnlyShowIn=GNOME;Sash;\n"));
        t.write("onlyx.desktop", &app("onlyx", "OnlyShowIn=GNOME;\n"));
        t.write("not.desktop", &app("not", "NotShowIn=Sash;\n"));
        t.write("notx.desktop", &app("notx", "NotShowIn=GNOME;\n"));
        t.write("case.desktop", &app("case", "OnlyShowIn=sash;\n"));
        let mut n: Vec<String> = scan(std::slice::from_ref(&t.0), "C", &["Sash"])
            .into_iter()
            .map(|e| e.id)
            .collect();
        n.sort();
        assert_eq!(n, ["notx.desktop", "only.desktop"]);
        let mut n: Vec<String> = scan(std::slice::from_ref(&t.0), "C", &[])
            .into_iter()
            .map(|e| e.id)
            .collect();
        n.sort();
        assert_eq!(n, ["not.desktop", "notx.desktop"]);
    }

    #[test]
    fn subdirectory_ids_and_locale() {
        let t = Temp::new();
        t.write(
            "kde4/foo.desktop",
            &format!("{}Name[da]=Dansk\n", app("Foo", "")),
        );
        t.write("a/b/c.desktop", &app("C", ""));
        let mut n = names(&scan(std::slice::from_ref(&t.0), "da_DK.UTF-8", &[]));
        n.sort();
        assert_eq!(
            n,
            [
                pair("a-b-c.desktop", "C"),
                pair("kde4-foo.desktop", "Dansk")
            ]
        );
    }

    #[test]
    fn symlink_loop_terminates() {
        let t = Temp::new();
        t.write("sub/x.desktop", &app("X", ""));
        let root = t.0.join("applications");
        std::os::unix::fs::symlink(&root, root.join("sub/loop")).unwrap();
        std::os::unix::fs::symlink("../sub", root.join("sub/self")).unwrap();
        let got = scan(std::slice::from_ref(&t.0), "C", &[]);
        assert_eq!(names(&got), [pair("sub-x.desktop", "X")]);
    }

    #[test]
    fn oversized_file_skipped_in_scan() {
        let t = Temp::new();
        t.write(
            "big.desktop",
            &app("Big", &format!("Comment={}\n", "a".repeat(MAX_FILE_BYTES))),
        );
        t.write("ok.desktop", &app("Ok", ""));
        assert_eq!(
            names(&scan(std::slice::from_ref(&t.0), "C", &[])),
            [pair("ok.desktop", "Ok")]
        );
    }

    #[test]
    fn flatpak_folders_come_last_once() {
        let p = |l: &[&str]| l.iter().map(PathBuf::from).collect::<Vec<_>>();
        let dirs = p(&["/home/u/.local/share", "/usr/share"]);
        assert_eq!(
            with_flatpak(dirs.clone(), Some(Path::new("/home/u/.local/share"))),
            p(&[
                "/home/u/.local/share",
                "/usr/share",
                "/home/u/.local/share/flatpak/exports/share",
                "/var/lib/flatpak/exports/share",
            ])
        );
        // Already listed (flatpak's own profile script sets XDG_DATA_DIRS): kept where
        // the session put them, never twice.
        let session = p(&[
            "/home/u/.local/share",
            "/home/u/.local/share/flatpak/exports/share",
            "/var/lib/flatpak/exports/share",
            "/usr/share",
        ]);
        assert_eq!(
            with_flatpak(session.clone(), Some(Path::new("/home/u/.local/share"))),
            session
        );
        assert_eq!(
            with_flatpak(dirs, None),
            p(&[
                "/home/u/.local/share",
                "/usr/share",
                "/var/lib/flatpak/exports/share"
            ]),
            "no home: the system's only"
        );
    }

    #[test]
    fn the_data_home() {
        assert_eq!(
            data_home(None, Some("/home/u")),
            Some(PathBuf::from("/home/u/.local/share"))
        );
        assert_eq!(
            data_home(Some("/d"), Some("/home/u")),
            Some(PathBuf::from("/d"))
        );
        assert_eq!(
            data_home(Some(""), Some("/home/u")),
            Some(PathBuf::from("/home/u/.local/share"))
        );
        assert_eq!(data_home(Some("rel"), Some("/home/u")), None);
        assert_eq!(data_home(None, Some("rel")), None);
        assert_eq!(data_home(None, None), None);
    }

    #[test]
    fn the_stamp_changes_with_the_applications_folder() {
        let t = Temp::new();
        let missing = t.0.join("none");
        let dirs = vec![t.0.clone(), missing];
        assert_eq!(stamp(&dirs)[1], None, "a missing folder");
        t.write("a.desktop", &app("A", ""));
        let before = stamp(&dirs);
        assert!(before[0].is_some());
        t.write("b.desktop", &app("B", ""));
        // Set apart explicitly: the file system's clock is coarse.
        let folder = fs::File::open(t.0.join("applications")).unwrap();
        folder
            .set_modified(before[0].unwrap() + std::time::Duration::from_secs(1))
            .unwrap();
        assert_ne!(stamp(&dirs), before);
    }
}
