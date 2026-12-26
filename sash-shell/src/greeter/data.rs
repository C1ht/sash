// SPDX-License-Identifier: Apache-2.0

//! What the login screen reads: the people on the machine (/etc/passwd), the sessions
//! (/usr/share/wayland-sessions), what it remembers (the last user and session, in the
//! greeter user's own state folder) and the users' pictures (AccountsService on the
//! system bus). Pure functions over text and folders where possible, so tests use
//! made-up files. User names, real names and session names are client text: never
//! logged.

use std::{
    io::{Read, Write},
    path::{Path, PathBuf},
};

use sash_text::ClientText;
use sash_ui::desktop;

/// Accounts with a UID in FIRST_UID..LAST_UID are people (the Debian and Arch
/// ranges); system accounts and `nobody` (65534) are not.
pub const FIRST_UID: u32 = 1000;
pub const LAST_UID: u32 = 60000;
/// /etc/passwd is read up to this many bytes.
pub const MAX_PASSWD: u64 = 1 << 20;
/// Where the sessions are listed.
pub const SESSIONS: &str = "/usr/share/wayland-sessions";
/// At most this many session files are read.
pub const MAX_SESSION_FILES: usize = 64;
/// Sash's own session file (chosen when nothing is remembered).
pub const SASH_SESSION: &str = "sash.desktop";
/// The remembered choices' file, under the state folder; read up to MAX_MEMORY bytes.
pub const MEMORY_FILE: &str = "sash-greeter/last";
pub const MAX_MEMORY: u64 = 4096;
/// Pictures are AccountsService's copies only, at most this large, drawn from at most
/// PICTURE_SIDE pixels square.
pub const PICTURES: &str = "/var/lib/AccountsService/icons/";
pub const MAX_PICTURE: u64 = 1 << 20;
pub const PICTURE_SIDE: u32 = 256;

/// A person who can log in.
#[derive(Clone, PartialEq, Eq)]
pub struct Account {
    /// The login name (what sash-dm gets).
    pub name: String,
    /// The real name (GECOS, up to the first comma); empty if none.
    pub real: String,
    pub uid: u32,
}

impl Account {
    /// What the picker shows: the real name, else the login name.
    pub fn shown(&self) -> &str {
        if self.real.trim().is_empty() {
            &self.name
        } else {
            self.real.trim()
        }
    }
}

/// The people in /etc/passwd's `text`: a UID in range and a login shell (an empty one
/// is /bin/sh; nologin and false are none), sorted by UID. Comments, NIS lines and
/// malformed lines are skipped.
pub fn people(text: &str) -> Vec<Account> {
    let mut out: Vec<Account> = text
        .lines()
        .filter_map(|line| {
            if line.starts_with(['#', '+', '-']) {
                return None;
            }
            let f: Vec<&str> = line.split(':').collect();
            if f.len() != 7 {
                return None;
            }
            let name = f[0];
            let uid: u32 = f[2].parse().ok()?;
            let shell = f[6].trim();
            let no_shell = shell.ends_with("nologin") || shell.ends_with("false");
            let usable = !name.is_empty()
                && name.len() <= 64
                && !name.chars().any(|c| c.is_control() || c.is_whitespace());
            (usable && (FIRST_UID..LAST_UID).contains(&uid) && !no_shell).then(|| Account {
                name: name.to_owned(),
                real: f[4].split(',').next().unwrap_or("").to_owned(),
                uid,
            })
        })
        .collect();
    out.sort_by_key(|a| a.uid);
    out.dedup_by(|a, b| a.name == b.name);
    out
}

/// The people on this machine (/etc/passwd).
pub fn system_people() -> Vec<Account> {
    let mut text = String::new();
    let read = std::fs::File::open("/etc/passwd")
        .and_then(|f| f.take(MAX_PASSWD).read_to_string(&mut text));
    if read.is_err() {
        return Vec::new();
    }
    people(&text)
}

/// A session to start.
#[derive(Clone)]
pub struct Session {
    /// The file's name ("sash.desktop"): what is remembered.
    pub id: String,
    pub name: ClientText,
    /// The command, split per the Desktop Entry spec (never through a shell).
    pub cmd: Vec<String>,
}

/// The sessions in `dir` (`*.desktop` files): Name and Exec; hidden, NoDisplay,
/// TryExec missing and unparsable entries are left out. Sorted by name. A session file
/// without `Type` (allowed for sessions) is read as an application.
pub fn sessions(dir: &Path, path_var: Option<&str>) -> Vec<Session> {
    let Ok(read) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut out: Vec<Session> = read
        .flatten()
        .filter_map(|e| {
            let id = e.file_name().to_str()?.to_owned();
            (id.ends_with(".desktop") && !id.starts_with('.')).then_some((id, e.path()))
        })
        .take(MAX_SESSION_FILES)
        .filter_map(|(id, path)| {
            let meta = std::fs::metadata(&path).ok()?;
            if !meta.is_file() || meta.len() > 64 * 1024 {
                return None;
            }
            let bytes = sash_ui::plain::read(&path, 64 * 1024).ok()?;
            session(&bytes, &id, &path, path_var)
        })
        .collect();
    out.sort_by(|a, b| a.name.cmp_caseless(&b.name));
    out
}

/// One session file's entry.
pub fn session(bytes: &[u8], id: &str, path: &Path, path_var: Option<&str>) -> Option<Session> {
    let entry = match desktop::parse(bytes, id, "", Some(path)) {
        Err(desktop::ParseError::MissingType) => {
            let text = std::str::from_utf8(bytes).ok()?;
            let typed = text.replacen("[Desktop Entry]", "[Desktop Entry]\nType=Application", 1);
            desktop::parse(typed.as_bytes(), id, "", Some(path)).ok()?
        }
        other => other.ok()?,
    };
    if entry.hidden || entry.no_display || !entry.try_exec_ok(path_var) {
        return None;
    }
    let cmd = entry.command(&[]);
    (!cmd.is_empty()).then(|| Session {
        id: id.to_owned(),
        name: entry.name.clone(),
        cmd,
    })
}

/// The last user and session picked (a successful login).
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Memory {
    pub user: Option<String>,
    pub session: Option<String>,
}

/// The remembered choices' file: in `$XDG_STATE_HOME`, else `$HOME/.local/state`
/// (sash-dm's user: /var/lib/sash/dm), only absolute paths.
pub fn memory_path(env: impl Fn(&str) -> Option<std::ffi::OsString>) -> Option<PathBuf> {
    let state = env("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|h| h.join(".local/state"))
        })?;
    Some(state.join(MEMORY_FILE))
}

/// Reads the remembered choices (nothing if missing, too long or odd).
pub fn read_memory(path: &Path) -> Memory {
    let mut text = String::new();
    let read =
        sash_ui::plain::open(path).and_then(|f| f.take(MAX_MEMORY).read_to_string(&mut text));
    if read.is_err() {
        return Memory::default();
    }
    let mut memory = Memory::default();
    for line in text.lines() {
        match line.split_once('=') {
            Some(("user", v)) if !v.is_empty() => memory.user = Some(v.to_owned()),
            Some(("session", v)) if !v.is_empty() && !v.contains('/') => {
                memory.session = Some(v.to_owned())
            }
            _ => {}
        }
    }
    memory
}

/// Writes the remembered choices (a folder of mode 0700, a file of 0600, replaced
/// atomically). Failing is fine: the greeter's home may be read-only. Never synced to the
/// disk: the login waits for this program to end, on a busy disk for seconds (seen in the
/// test guest); a power cut right then loses a choice, no more.
pub fn write_memory(path: &Path, memory: &Memory) -> std::io::Result<()> {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let line_ok = |v: &Option<String>| v.as_deref().is_none_or(|v| !v.contains(['\n', '\r']));
    if !line_ok(&memory.user) || !line_ok(&memory.session) {
        return Err(std::io::ErrorKind::InvalidInput.into());
    }
    let dir = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    let tmp = dir.join(".last.tmp");
    {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&tmp)?;
        let mut text = String::new();
        if let Some(u) = &memory.user {
            text.push_str(&format!("user={u}\n"));
        }
        if let Some(s) = &memory.session {
            text.push_str(&format!("session={s}\n"));
        }
        file.write_all(text.as_bytes())?;
    }
    std::fs::rename(&tmp, path)
}

/// The index to pick at start: the remembered one if it is there, else `fallback`'s,
/// else the first.
pub fn pick<T>(
    items: &[T],
    key: impl Fn(&T) -> &str,
    remembered: Option<&str>,
    fallback: Option<&str>,
) -> usize {
    let find = |k: Option<&str>| k.and_then(|k| items.iter().position(|i| key(i) == k));
    find(remembered).or_else(|| find(fallback)).unwrap_or(0)
}

/// A user's picture from AccountsService's copy at `path` (PNG or JPEG by content),
/// square, premultiplied RGBA of PICTURE_SIDE; None if it is not one or too large.
pub fn picture(path: &Path) -> Option<crate::system::media::Art> {
    picture_in(path, Path::new(PICTURES))
}

/// As `picture`, for a picture under `root` (PICTURES outside tests).
pub fn picture_in(path: &Path, root: &Path) -> Option<crate::system::media::Art> {
    let bytes = picture_bytes(path, root)?;
    let rgba = sash_ui::wallpaper::cover_bytes(&bytes, (PICTURE_SIDE, PICTURE_SIDE), 4096).ok()?;
    Some(crate::system::media::Art {
        rgba,
        side: PICTURE_SIDE,
    })
}

/// The bytes of the picture file at `path`: a plain absolute path under `root`, a
/// regular file of at most MAX_PICTURE bytes; None otherwise (Settings keeps them for
/// Undo before a reset).
pub fn picture_bytes(path: &Path, root: &Path) -> Option<Vec<u8>> {
    let plain = path.components().all(|c| {
        matches!(
            c,
            std::path::Component::RootDir | std::path::Component::Normal(_)
        )
    });
    if !plain || !path.is_absolute() || !path.starts_with(root) {
        return None;
    }
    let file = sash_ui::plain::open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() > MAX_PICTURE {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    file.take(MAX_PICTURE).read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// Asks AccountsService (the system bus) for each user's picture on a thread; each
/// found one is sent with the user's index, then `woken` is called. Nothing when the
/// bus or the service is missing. main.rs only: tests never reach a bus.
pub fn fetch_pictures(
    names: Vec<String>,
    found: std::sync::mpsc::Sender<(usize, crate::system::media::Art)>,
    woken: impl Fn() + Send + 'static,
) {
    let _ = std::thread::Builder::new()
        .name("accounts".into())
        .spawn(move || {
            let Ok(bus) = zbus::blocking::connection::Builder::system()
                .and_then(|b| b.method_timeout(std::time::Duration::from_secs(5)).build())
            else {
                return;
            };
            for (i, name) in names.iter().enumerate() {
                let Some(path) = icon_file(&bus, name) else {
                    continue;
                };
                if let Some(art) = picture(Path::new(&path))
                    && found.send((i, art)).is_ok()
                {
                    woken();
                }
            }
        });
}

/// AccountsService's IconFile for `name`.
fn icon_file(bus: &zbus::blocking::Connection, name: &str) -> Option<String> {
    let reply = bus
        .call_method(
            Some("org.freedesktop.Accounts"),
            "/org/freedesktop/Accounts",
            Some("org.freedesktop.Accounts"),
            "FindUserByName",
            &(name,),
        )
        .ok()?;
    let user: zbus::zvariant::OwnedObjectPath = reply.body().deserialize().ok()?;
    let reply = bus
        .call_method(
            Some("org.freedesktop.Accounts"),
            user.as_str(),
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &("org.freedesktop.Accounts.User", "IconFile"),
        )
        .ok()?;
    let value: zbus::zvariant::OwnedValue = reply.body().deserialize().ok()?;
    String::try_from(value).ok().filter(|p| !p.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWD: &str = "\
root:x:0:0:root:/root:/bin/bash
daemon:x:1:1:daemon:/usr/sbin:/usr/sbin/nologin
sash-dm:x:997:997::/var/lib/sash/dm:/usr/sbin/nologin
bob:x:1001:1001:Bob Builder,,,:/home/bob:/bin/zsh
alice:x:1000:1000:Alice Example,Room 1:/home/alice:/bin/bash
quiet:x:1002:1002::/home/quiet:/usr/bin/false
plain:x:1003:1003::/home/plain:
nobody:x:65534:65534:nobody:/nonexistent:/usr/sbin/nologin
high:x:60001:60001::/home/high:/bin/sh
+nis
# a comment
broken:x:notanumber:1::/:/bin/sh
short:x:1004
";

    #[test]
    fn people_are_real_accounts_with_a_shell() {
        let p = people(PASSWD);
        let names: Vec<&str> = p.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["alice", "bob", "plain"]);
        assert_eq!(p[0].shown(), "Alice Example");
        assert_eq!(p[1].shown(), "Bob Builder");
        assert_eq!(p[2].shown(), "plain", "no real name: the login name");
    }

    fn dir(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("sash-greeter-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn sessions_from_a_folder() {
        let d = dir("sessions");
        let w = |name: &str, text: &str| std::fs::write(d.join(name), text).unwrap();
        w(
            "sash.desktop",
            "[Desktop Entry]\nType=Application\nName=Sash\nExec=/usr/bin/sash-wm\n",
        );
        w(
            "hyprland.desktop",
            "[Desktop Entry]\nName=Hyprland\nComment=x\nExec=Hyprland --config \"/etc/a b.conf\"\nType=Application\n",
        );
        // No Type (allowed in session files).
        w(
            "notype.desktop",
            "[Desktop Entry]\nName=Plain\nExec=/usr/bin/plain %U\n",
        );
        w(
            "hidden.desktop",
            "[Desktop Entry]\nType=Application\nName=Gone\nExec=x\nHidden=true\n",
        );
        w(
            "nodisplay.desktop",
            "[Desktop Entry]\nType=Application\nName=No\nExec=x\nNoDisplay=true\n",
        );
        w(
            "missing.desktop",
            "[Desktop Entry]\nType=Application\nName=Missing\nExec=x\nTryExec=/nonexistent/x\n",
        );
        w("broken.desktop", "this is not an entry");
        w(
            "readme.txt",
            "[Desktop Entry]\nType=Application\nName=Txt\nExec=x\n",
        );
        let s = sessions(&d, Some("/usr/bin"));
        let names: Vec<ClientText> = s.iter().map(|s| s.name.clone()).collect();
        assert!(names == ["Hyprland", "Plain", "Sash"].map(ClientText::from).to_vec());
        assert_eq!(s[0].cmd, ["Hyprland", "--config", "/etc/a b.conf"]);
        assert_eq!(s[1].cmd, ["/usr/bin/plain"], "field codes dropped");
        assert_eq!(s[2].id, "sash.desktop");
        assert_eq!(pick(&s, |s| s.id.as_str(), None, Some(SASH_SESSION)), 2);
        assert_eq!(
            pick(
                &s,
                |s| s.id.as_str(),
                Some("hyprland.desktop"),
                Some(SASH_SESSION)
            ),
            0
        );
        assert_eq!(
            pick(
                &s,
                |s| s.id.as_str(),
                Some("gone.desktop"),
                Some(SASH_SESSION)
            ),
            2
        );
        assert!(sessions(&d.join("none"), None).is_empty());
        std::fs::remove_dir_all(&d).unwrap();
    }

    /// The session file Sash ships (data/sash.desktop) reads as Sash's session.
    #[test]
    fn the_shipped_session_file() {
        let bytes = include_bytes!("../../../data/sash.desktop");
        let entry = desktop::parse(bytes, SASH_SESSION, "", None).expect("parses");
        assert!(entry.name == ClientText::from("Sash"));
        assert_eq!(entry.command(&[]), ["/usr/bin/sash-wm", "--backend", "drm"]);
        assert_eq!(entry.try_exec.as_deref(), Some("/usr/bin/sash-wm"));
    }

    #[test]
    fn memory_round_trip_and_odd_files() {
        let d = dir("memory");
        let env = |state: PathBuf| {
            move |k: &str| (k == "XDG_STATE_HOME").then(|| state.clone().into_os_string())
        };
        let path = memory_path(env(d.clone())).unwrap();
        assert_eq!(path, d.join("sash-greeter/last"));
        assert!(read_memory(&path) == Memory::default(), "nothing yet");
        let m = Memory {
            user: Some("alice".into()),
            session: Some("sash.desktop".into()),
        };
        write_memory(&path, &m).unwrap();
        assert!(read_memory(&path) == m);
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        // A line break in a name is refused; a path as a session is ignored.
        assert!(
            write_memory(
                &path,
                &Memory {
                    user: Some("a\nb".into()),
                    session: None
                }
            )
            .is_err()
        );
        std::fs::write(&path, "session=../../etc/x\nuser=\njunk\n").unwrap();
        assert!(read_memory(&path) == Memory::default());
        // Relative or missing state folders: HOME, else nothing.
        let home = |k: &str| (k == "HOME").then(|| "/var/lib/sash/dm".into());
        assert_eq!(
            memory_path(home),
            Some(PathBuf::from(
                "/var/lib/sash/dm/.local/state/sash-greeter/last"
            ))
        );
        assert_eq!(memory_path(|_| Some("relative".into())), None);
        std::fs::remove_dir_all(&d).unwrap();
    }

    #[test]
    fn pictures_only_from_accounts_service() {
        assert!(picture(Path::new("/etc/passwd")).is_none());
        assert!(
            picture(Path::new(
                "/var/lib/AccountsService/icons/../../../etc/shadow"
            ))
            .is_none()
        );
    }
}
