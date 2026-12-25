// SPDX-License-Identifier: Apache-2.0

//! The sessions that may start: the entries in /usr/share/wayland-sessions. The login
//! screen names a file; it is read and parsed here, as root, so what runs is always what
//! the system's own (root-owned) file says, never a command the login screen sent.

use std::{
    fs::File,
    io::Read,
    os::unix::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

/// Where the entries are.
pub const DIR: &str = "/usr/share/wayland-sessions";
const MAX_FILE: u64 = 64 * 1024;
const MAX_WORDS: usize = 64;
/// All words together (well under the control socket's frame cap).
const MAX_EXEC: usize = 4096;

/// What to start.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Session {
    pub argv: Vec<String>,
    /// DesktopNames, for XDG_CURRENT_DESKTOP ("A:B"); may be empty.
    pub desktops: String,
}

/// Sash's own desktop, exactly as data/sash.desktop starts it.
const SASH: [&str; 3] = [SASH_WM, "--backend", "drm"];
pub const SASH_WM: &str = "/usr/bin/sash-wm";

/// Whether `session` (read from its root-owned file) starts Sash's own desktop and
/// nothing else: only that one knows how to take the display over from the login screen.
/// A wrapper or any other argument is another program.
pub fn is_sash(session: &Session) -> bool {
    session.argv == SASH
}

/// The session `id` names in `dir`, if it is a plain file of `owner` (root) that nobody
/// else may write, and a valid entry.
pub fn find(dir: &Path, id: &str, owner: u32) -> Option<Session> {
    if !sash_dm::session_ok(id) {
        return None;
    }
    let file = File::options()
        .read(true)
        // Never a link, and never a wait on a pipe.
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC)
        .open(dir.join(id))
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.uid() != owner || meta.mode() & 0o022 != 0 || meta.len() > MAX_FILE {
        return None;
    }
    let mut text = String::new();
    file.take(MAX_FILE).read_to_string(&mut text).ok()?;
    parse(&text)
}

/// The entry in `text`: the [Desktop Entry] group's Exec and DesktopNames. None when it
/// is hidden, not an application, or has no usable Exec.
fn parse(text: &str) -> Option<Session> {
    let mut lines = text
        .lines()
        .map(str::trim)
        .skip_while(|l| *l != "[Desktop Entry]")
        .skip(1)
        .take_while(|l| !l.starts_with('['))
        .filter(|l| !l.starts_with('#'))
        .filter_map(|l| l.split_once('='))
        .map(|(k, v)| (k.trim_end(), v.trim_start()));
    let (mut exec, mut desktops) = (None, String::new());
    lines.try_for_each(|(key, value)| {
        match key {
            "Hidden" if value == "true" => return None,
            "Type" if value != "Application" => return None,
            "Exec" if exec.is_none() => exec = Some(value),
            "DesktopNames" => desktops = names(value),
            _ => {}
        }
        Some(())
    })?;
    Some(Session {
        argv: split(&unescape(exec?)?)?,
        desktops,
    })
}

/// DesktopNames as XDG_CURRENT_DESKTOP wants them; anything odd is left out.
fn names(value: &str) -> String {
    let ok = |n: &&str| {
        (1..=64).contains(&n.len())
            && n.bytes()
                .all(|b| b.is_ascii_alphanumeric() || b"-_.+".contains(&b))
    };
    let names: Vec<&str> = value.split(';').filter(ok).take(8).collect();
    names.join(":")
}

/// The Desktop Entry spec's escapes in a string value (the first of its two layers).
fn unescape(value: &str) -> Option<String> {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next()? {
                's' => ' ',
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                '\\' => '\\',
                _ => return None,
            },
            c => c,
        });
    }
    Some(out)
}

/// Splits an Exec value per the Desktop Entry spec: words, double quotes with
/// backslash escapes, `%%`; other field codes give nothing. Never through a shell.
fn split(exec: &str) -> Option<Vec<String>> {
    if exec.len() > MAX_EXEC || exec.chars().any(char::is_control) {
        return None;
    }
    let mut words = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = exec.chars();
    while let Some(c) = chars.next() {
        match c {
            ' ' => words.extend(word.take()),
            '"' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => word.push(chars.next()?),
                        c => word.push(c),
                    }
                }
            }
            '%' => match chars.next()? {
                '%' => word.get_or_insert_default().push('%'),
                c if c.is_ascii_alphabetic() => {}
                _ => return None,
            },
            c => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    let first_ok = words
        .first()
        .is_some_and(|w| !w.is_empty() && !w.starts_with('-'));
    (first_ok && words.len() <= MAX_WORDS).then_some(words)
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;
    use std::os::unix::fs::PermissionsExt;

    fn argv(exec: &str) -> Option<Vec<String>> {
        parse(&format!("[Desktop Entry]\nExec={exec}\n")).map(|s| s.argv)
    }

    #[test]
    fn entries() {
        let sash = parse(include_str!("../../data/sash.desktop")).unwrap();
        assert_eq!(sash.argv, ["/usr/bin/sash-wm", "--backend", "drm"]);
        assert_eq!(sash.desktops, "Sash");
        assert!(is_sash(&sash));
        for other in [
            "/usr/bin/sash-wm",
            "/usr/bin/sash-wm --greeter --backend drm",
            "/usr/bin/sash-wm --backend drm x",
            "sash-wm --backend drm",
            "/usr/local/bin/sash-wm --backend drm",
            "/usr/bin/env /usr/bin/sash-wm --backend drm",
            "/usr/bin/../bin/sash-wm --backend drm",
            "/usr/bin/start-hyprland",
        ] {
            let session = parse(&format!(
                "[Desktop Entry]\nExec={other}\nDesktopNames=Sash\n"
            ));
            assert!(!is_sash(&session.unwrap()), "{other}");
        }
        assert_eq!(argv("a \"b c\" d%%e %U").unwrap(), ["a", "b c", "d%e"]);
        assert_eq!(argv(r#"a "x\\"y""#).unwrap(), ["a", "x\"y"]);
        assert_eq!(argv("a \"b c"), None, "an open quote");
        assert_eq!(
            argv(r#"a "x\\\\y""#).unwrap(),
            ["a", r"x\y"],
            "both escape layers"
        );
        assert_eq!(
            argv("a '$HOME' `x` ;").unwrap(),
            ["a", "'$HOME'", "`x`", ";"],
            "only words"
        );
        for wrong in ["", "%U", "-c x", "a \\q", "a\\nb", "\"\" x", "a %"] {
            assert_eq!(argv(wrong), None, "{wrong}");
        }
        assert!(parse("[Desktop Entry]\nExec=a\nHidden=true\n").is_none());
        assert!(parse("[Desktop Entry]\nExec=a\nType=Link\n").is_none());
        assert!(parse("Exec=a\n[Other]\nExec=b\n").is_none());
        assert!(parse("[Desktop Entry]\nName=x\n[Desktop Action a]\nExec=b\n").is_none());
        assert_eq!(names("A;B;;a b;x=y;"), "A:B");
    }

    #[test]
    fn only_plain_files_of_the_owner() {
        let dir = std::env::temp_dir().join(format!("sash-dm-sessions-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("folder.desktop")).unwrap();
        let me = nix::unistd::getuid().as_raw();
        let write = |name: &str, mode: u32| {
            std::fs::write(dir.join(name), "[Desktop Entry]\nExec=/bin/x\n").unwrap();
            std::fs::set_permissions(dir.join(name), std::fs::Permissions::from_mode(mode))
                .unwrap();
        };
        write("good.desktop", 0o644);
        write("open.desktop", 0o666);
        write("notes.txt", 0o644);
        std::os::unix::fs::symlink("good.desktop", dir.join("link.desktop")).unwrap();
        assert!(find(&dir, "good.desktop", me).is_some());
        assert!(
            find(&dir, "good.desktop", me + 1).is_none(),
            "another owner"
        );
        for id in [
            "open.desktop",
            "notes.txt",
            "link.desktop",
            "folder.desktop",
            "none.desktop",
            "../good.desktop",
            "./good.desktop",
            "folder.desktop/../good.desktop",
        ] {
            assert!(find(&dir, id, me).is_none(), "{id}");
        }
        let absolute = dir.join("good.desktop");
        assert!(find(&dir, absolute.to_str().unwrap(), me).is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    proptest! {
        #[test]
        fn any_entry(text in "\\PC{0,200}", exec in "[a-z\"\\\\% -]{0,60}") {
            let _ = parse(&text);
            if let Some(words) = argv(&exec) {
                prop_assert!(!words.is_empty() && words.len() <= MAX_WORDS);
            }
        }
    }
}
