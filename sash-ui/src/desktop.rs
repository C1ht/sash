// SPDX-License-Identifier: Apache-2.0

//! Desktop Entry files (Desktop Entry Specification 1.5): parsing one file into a
//! [`DesktopEntry`] and finding the entries of a system ([`scan`]).
//!
//! Everything read from a file is untrusted. Text that will be shown is held as
//! [`ClientText`]; the types here have no `Debug` output of file content, and nothing
//! is printed or logged.

mod exec;
mod ini;
mod scan;

use std::fmt;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use sash_text::ClientText;

pub use exec::{Exec, Takes};
pub use ini::Locale;
pub use scan::{
    FLATPAK_SYSTEM, cache_home, calculator_cache, data_dirs, data_home, flatpak_user, scan,
    session_calculator_cache, session_software_cache, software_cache, stamp, with_flatpak,
};

use ini::{Group, parse_groups};

/// Largest file that is read; bigger files are skipped.
pub const MAX_FILE_BYTES: usize = 64 * 1024;
/// Longest line in bytes.
pub const MAX_LINE_BYTES: usize = 4096;
/// Most keys in one group. Firefox's entry has 567 (a name, comment, generic name and
/// keywords per language); the file cap bounds the work anyway.
pub const MAX_KEYS_PER_GROUP: usize = 2048;
/// Most groups in one file.
pub const MAX_GROUPS: usize = 64;
/// Most actions kept per entry.
pub const MAX_ACTIONS: usize = 32;
/// Most entries returned by one scan.
pub const MAX_ENTRIES: usize = 4096;
/// Most items kept from one list value.
pub const MAX_LIST_ITEMS: usize = 256;
/// Deepest directory level below `applications/` that a scan enters.
pub const MAX_SCAN_DEPTH: usize = 8;

/// Why a file is not a usable application entry. Carries no file content.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ParseError {
    TooLarge,
    NotUtf8,
    LineTooLong,
    /// A line that is not a comment, a group header or `key=value`, or a bad key name.
    Syntax,
    TooManyGroups,
    TooManyKeys,
    DuplicateKey,
    DuplicateGroup,
    /// The first group is not `[Desktop Entry]`.
    NoDesktopEntry,
    /// A boolean that is neither "true" nor "false".
    InvalidBool,
    MissingType,
    /// Type is Link, Directory or something else.
    NotApplication,
    MissingName,
    MissingExec,
    /// DBusActivatable=true without Exec: not supported.
    DBusOnly,
    InvalidExec,
    /// Hidden=true and otherwise unusable: the id is still deleted in a scan.
    Hidden,
}

/// A `[Desktop Action <id>]`.
#[derive(Clone)]
pub struct Action {
    pub id: String,
    pub name: ClientText,
    pub icon: Option<String>,
    pub exec: Exec,
}

impl fmt::Debug for Action {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Action").finish_non_exhaustive()
    }
}

/// One application entry.
#[derive(Clone)]
pub struct DesktopEntry {
    /// The desktop file id, e.g. `kde4-foo.desktop`.
    pub id: String,
    /// The translated Name.
    pub name: ClientText,
    pub generic_name: Option<ClientText>,
    pub comment: Option<ClientText>,
    /// An icon name or an absolute path, as written; not resolved here.
    pub icon: Option<String>,
    pub exec: Exec,
    pub try_exec: Option<String>,
    /// The working directory (`Path`).
    pub path: Option<String>,
    pub terminal: bool,
    pub no_display: bool,
    pub hidden: bool,
    pub only_show_in: Vec<String>,
    pub not_show_in: Vec<String>,
    pub keywords: Vec<ClientText>,
    pub categories: Vec<String>,
    /// The MIME types it opens (`MimeType`).
    pub mime_types: Vec<String>,
    pub startup_notify: bool,
    pub startup_wm_class: Option<String>,
    /// The app says it sends notifications (`X-GNOME-UsesNotifications=true`): Settings'
    /// Notifications page lists it. Anything but "true" is false (never an error).
    pub uses_notifications: bool,
    pub actions: Vec<Action>,
    /// The translated Name as plain text, for `%c`.
    name_raw: String,
    /// Where the file was read from, for `%k`.
    source: Option<PathBuf>,
}

impl fmt::Debug for DesktopEntry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DesktopEntry")
            .field("actions", &self.actions.len())
            .finish_non_exhaustive()
    }
}

impl DesktopEntry {
    /// The argument vector that starts the application with `files` (paths or URLs).
    pub fn command(&self, files: &[&str]) -> Vec<String> {
        self.argv_of(&self.exec, files)
    }

    /// The argument vector of one of the entry's actions.
    pub fn action_command(&self, action: &Action, files: &[&str]) -> Vec<String> {
        self.argv_of(&action.exec, files)
    }

    fn argv_of(&self, exec: &Exec, files: &[&str]) -> Vec<String> {
        exec.argv(
            files,
            self.icon.as_deref(),
            &self.name_raw,
            self.source.as_deref().and_then(Path::to_str),
        )
    }

    /// TryExec check: no TryExec is fine; an absolute path must be an executable file;
    /// a bare name is searched in the directories of `path_var` (a PATH-style string).
    pub fn try_exec_ok(&self, path_var: Option<&str>) -> bool {
        let Some(t) = self.try_exec.as_deref().filter(|t| !t.is_empty()) else {
            return true;
        };
        if t.starts_with('/') {
            return is_executable(Path::new(t));
        }
        if t.contains('/') {
            return false;
        }
        path_var.is_some_and(|p| {
            p.split(':')
                .filter(|d| d.starts_with('/'))
                .any(|d| is_executable(&Path::new(d).join(t)))
        })
    }

    /// The file the entry was read from, if it came from one.
    pub fn source(&self) -> Option<&Path> {
        self.source.as_deref()
    }

    /// Whether the entry is shown in the given desktops (OnlyShowIn and NotShowIn,
    /// case-sensitive).
    pub fn shown_in(&self, current_desktop: &[&str]) -> bool {
        let listed = |list: &[String]| list.iter().any(|d| current_desktop.contains(&d.as_str()));
        (self.only_show_in.is_empty() || listed(&self.only_show_in)) && !listed(&self.not_show_in)
    }
}

fn is_executable(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

/// Parse one file. `id` is its desktop file id, `locale` a string such as
/// "da_DK.UTF-8@euro", `source` the file's location (for `%k`).
/// Never panics; only Type=Application entries give `Ok`.
pub fn parse(
    bytes: &[u8],
    id: &str,
    locale: &str,
    source: Option<&Path>,
) -> Result<DesktopEntry, ParseError> {
    parse_with(bytes, id, &Locale::parse(locale), source)
}

pub(crate) fn parse_with(
    bytes: &[u8],
    id: &str,
    locale: &Locale,
    source: Option<&Path>,
) -> Result<DesktopEntry, ParseError> {
    if bytes.len() > MAX_FILE_BYTES {
        return Err(ParseError::TooLarge);
    }
    let text = std::str::from_utf8(bytes).map_err(|_| ParseError::NotUtf8)?;
    let groups = parse_groups(text)?;
    let main = &groups[0];

    match main.raw("Type") {
        None => return Err(ParseError::MissingType),
        Some("Application") => {}
        Some(_) => return Err(ParseError::NotApplication),
    }
    let hidden = main.boolean("Hidden")?;
    let no_display = main.boolean("NoDisplay")?;
    let terminal = main.boolean("Terminal")?;
    let startup_notify = main.boolean("StartupNotify")?;
    let dbus = main.boolean("DBusActivatable")?;

    // A deleted entry only has to be recognisable as one.
    let required = |e: ParseError| if hidden { ParseError::Hidden } else { e };
    let name_raw = main
        .localized_string("Name", locale)
        .ok_or_else(|| required(ParseError::MissingName))?;
    let exec = match main.string("Exec") {
        Some(e) => Exec::parse(&e).map_err(required)?,
        None if dbus => return Err(required(ParseError::DBusOnly)),
        None => return Err(required(ParseError::MissingExec)),
    };

    let text_of = |key: &str| {
        main.localized_string(key, locale)
            .filter(|s| !s.is_empty())
            .map(|s| ClientText::from(s.as_str()))
    };
    let keywords = main
        .localized("Keywords", locale)
        .map(ini::split_list)
        .unwrap_or_default()
        .iter()
        .map(|k| ClientText::from(k.as_str()))
        .collect();
    let opt = |key: &str| main.string(key).filter(|s| !s.is_empty());

    Ok(DesktopEntry {
        id: id.to_owned(),
        name: ClientText::from(name_raw.as_str()),
        generic_name: text_of("GenericName"),
        comment: text_of("Comment"),
        icon: main
            .localized_string("Icon", locale)
            .filter(|s| !s.is_empty()),
        exec,
        try_exec: opt("TryExec"),
        path: opt("Path"),
        terminal,
        no_display,
        hidden,
        only_show_in: main.list("OnlyShowIn"),
        not_show_in: main.list("NotShowIn"),
        keywords,
        categories: main.list("Categories"),
        mime_types: main.list("MimeType"),
        startup_notify,
        startup_wm_class: opt("StartupWMClass"),
        uses_notifications: main.raw("X-GNOME-UsesNotifications") == Some("true"),
        actions: parse_actions(main, &groups, locale),
        name_raw,
        source: source.map(Path::to_path_buf),
    })
}

/// Actions listed in `Actions=` that have a valid group; a broken action is skipped.
fn parse_actions(main: &Group, groups: &[Group], locale: &Locale) -> Vec<Action> {
    let mut out = Vec::new();
    for aid in main.list("Actions") {
        if out.len() >= MAX_ACTIONS {
            break;
        }
        if aid.is_empty() || !aid.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            continue;
        }
        let want = format!("Desktop Action {aid}");
        let Some(g) = groups.iter().find(|g| g.name == want) else {
            continue;
        };
        let (Some(name), Some(exec)) = (
            g.localized_string("Name", locale),
            g.string("Exec").and_then(|e| Exec::parse(&e).ok()),
        ) else {
            continue;
        };
        out.push(Action {
            id: aid,
            name: ClientText::from(name.as_str()),
            icon: g.localized_string("Icon", locale).filter(|s| !s.is_empty()),
            exec,
        });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPEC: &str = "# comment\n\n[Desktop Entry]\nVersion=1.0\nType=Application\n\
        Name=Foo Viewer\nName[da]=Foo-fremviser\nGenericName=Viewer\nComment=View foos\n\
        Exec=fooview %F\nIcon=fooview\nTerminal=false\nCategories=Graphics;Viewer;\n\
        Keywords=a\\;b;c;\nMimeType=image/x-foo;\nActions=Gallery;Create;Broken;\n\n\
        [Desktop Action Gallery]\nExec=fooview --gallery\nName=Browse Gallery\n\n\
        [Desktop Action Create]\nExec=fooview --create-new\nName=Create a new Foo!\n\
        Icon=fooview-new\n\n[Desktop Action Broken]\nName=No exec\n";

    fn entry(text: &str) -> Result<DesktopEntry, ParseError> {
        parse(text.as_bytes(), "t.desktop", "C", None)
    }

    #[test]
    fn spec_example() {
        let e = parse(SPEC.as_bytes(), "foo.desktop", "da_DK.UTF-8", None).unwrap();
        assert_eq!(e.id, "foo.desktop");
        assert_eq!(e.name_raw, "Foo-fremviser");
        assert!(e.name == ClientText::from("Foo-fremviser"));
        assert_eq!(e.icon.as_deref(), Some("fooview"));
        assert_eq!(e.categories, ["Graphics", "Viewer"]);
        assert_eq!(e.keywords.len(), 2);
        assert!(e.keywords[0] == ClientText::from("a;b"));
        assert_eq!(e.actions.len(), 2);
        assert_eq!(e.actions[0].id, "Gallery");
        assert_eq!(e.actions[1].icon.as_deref(), Some("fooview-new"));
        assert!(!e.terminal && !e.no_display && !e.hidden && !e.startup_notify);
        assert_eq!(e.command(&["/a", "/b"]), ["fooview", "/a", "/b"]);
        assert_eq!(
            e.action_command(&e.actions[0], &["/a"]),
            ["fooview", "--gallery"]
        );
        let c = entry(SPEC).unwrap();
        assert_eq!(c.name_raw, "Foo Viewer");
    }

    #[test]
    fn exec_escape_levels() {
        // File level `\\` is one backslash for the Exec parser: `"a\b"` is invalid
        // there, `"a\\b"` at file level is `"a\b"`... which is also invalid; the
        // quoted backslash needs `\\\\` in the file.
        let e =
            entry("[Desktop Entry]\nType=Application\nName=x\nExec=p \"a\\\\\\\\b\"\n").unwrap();
        assert_eq!(e.command(&[]), ["p", "a\\b"]);
        let e = entry("[Desktop Entry]\nType=Application\nName=x\nExec=p a\\sb\n").unwrap();
        assert_eq!(e.command(&[]), ["p", "a", "b"]);
    }

    #[test]
    fn percent_k_and_c_and_i() {
        let t = "[Desktop Entry]\nType=Application\nName=My\\sApp\nIcon=ico\nExec=p %c %k %i\n";
        let e = parse(
            t.as_bytes(),
            "a.desktop",
            "C",
            Some(Path::new("/d/a.desktop")),
        )
        .unwrap();
        assert_eq!(
            e.command(&[]),
            ["p", "My App", "/d/a.desktop", "--icon", "ico"]
        );
    }

    /// X-GNOME-UsesNotifications: "true" lists the app on Settings' Notifications page;
    /// any other value is false and never fails the entry.
    #[test]
    fn uses_notifications() {
        let t = |v: &str| {
            format!(
                "[Desktop Entry]\nType=Application\nName=x\nExec=p\nX-GNOME-UsesNotifications={v}\n"
            )
        };
        assert!(entry(&t("true")).unwrap().uses_notifications);
        for other in ["false", "True", "1", ""] {
            assert!(!entry(&t(other)).unwrap().uses_notifications, "{other}");
        }
        let plain = "[Desktop Entry]\nType=Application\nName=x\nExec=p\n";
        assert!(!entry(plain).unwrap().uses_notifications);
    }

    #[test]
    fn invalid_booleans() {
        for bad in ["True", "1", "yes", "", "TRUE"] {
            for key in [
                "Terminal",
                "NoDisplay",
                "Hidden",
                "StartupNotify",
                "DBusActivatable",
            ] {
                let t = format!("[Desktop Entry]\nType=Application\nName=x\nExec=p\n{key}={bad}\n");
                assert_eq!(
                    entry(&t).unwrap_err(),
                    ParseError::InvalidBool,
                    "{key}={bad}"
                );
            }
        }
        let t =
            "[Desktop Entry]\nType=Application\nName=x\nExec=p\nTerminal=true\nNoDisplay=true\n";
        let e = entry(t).unwrap();
        assert!(e.terminal && e.no_display);
    }

    #[test]
    fn duplicate_keys_and_group_order() {
        let t = "[Desktop Entry]\nType=Application\nName=x\nName=y\nExec=p\n";
        assert_eq!(entry(t).unwrap_err(), ParseError::DuplicateKey);
        let t = "[Desktop Action A]\nName=x\n[Desktop Entry]\nType=Application\nName=x\nExec=p\n";
        assert_eq!(entry(t).unwrap_err(), ParseError::NoDesktopEntry);
        let t = "# c\n\n  \n[Desktop Entry]\nType=Application\nName=x\nExec=p\n";
        assert!(entry(t).is_ok());
    }

    #[test]
    fn type_filter() {
        let t = |ty: &str| format!("[Desktop Entry]\nType={ty}\nName=x\nExec=p\n");
        assert!(entry(&t("Application")).is_ok());
        assert_eq!(entry(&t("Link")).unwrap_err(), ParseError::NotApplication);
        assert_eq!(
            entry(&t("Directory")).unwrap_err(),
            ParseError::NotApplication
        );
        assert_eq!(
            entry("[Desktop Entry]\nName=x\nExec=p\n").unwrap_err(),
            ParseError::MissingType
        );
    }

    #[test]
    fn required_keys_and_dbus() {
        let base = "[Desktop Entry]\nType=Application\n";
        assert_eq!(
            entry(&format!("{base}Exec=p\n")).unwrap_err(),
            ParseError::MissingName
        );
        assert_eq!(
            entry(&format!("{base}Name=x\n")).unwrap_err(),
            ParseError::MissingExec
        );
        assert_eq!(
            entry(&format!("{base}Name=x\nDBusActivatable=true\n")).unwrap_err(),
            ParseError::DBusOnly
        );
        assert!(entry(&format!("{base}Name=x\nDBusActivatable=true\nExec=p\n")).is_ok());
        assert_eq!(
            entry(&format!("{base}Name=x\nExec=%f\n")).unwrap_err(),
            ParseError::InvalidExec
        );
        assert_eq!(
            entry(&format!("{base}Name=x\nHidden=true\n")).unwrap_err(),
            ParseError::Hidden
        );
    }

    #[test]
    fn limits() {
        let head = "[Desktop Entry]\nType=Application\nName=x\nExec=p\n";
        let big = format!("{head}Comment={}\n", "a".repeat(MAX_FILE_BYTES));
        assert_eq!(entry(&big).unwrap_err(), ParseError::TooLarge);
        let long = format!("{head}Comment={}\n", "a".repeat(MAX_LINE_BYTES));
        assert_eq!(entry(&long).unwrap_err(), ParseError::LineTooLong);
        let ok = format!("{head}Comment={}\n", "a".repeat(MAX_LINE_BYTES - 20));
        assert!(entry(&ok).is_ok());
        let mut keys = String::from(head);
        for i in 0..=MAX_KEYS_PER_GROUP {
            keys.push_str(&format!("X-K{i}=1\n"));
        }
        assert_eq!(entry(&keys).unwrap_err(), ParseError::TooManyKeys);
        // A translated entry like Firefox's (567 keys in its main group) is read.
        let mut translated = String::from(head);
        for i in 0..567 {
            translated.push_str(&format!("Name[x{i}]=Firefox\n"));
        }
        assert!(entry(&translated).is_ok(), "a heavily translated entry");
        let mut groups = String::from(head);
        for i in 0..MAX_GROUPS {
            groups.push_str(&format!("[G{i}]\n"));
        }
        assert_eq!(entry(&groups).unwrap_err(), ParseError::TooManyGroups);
        assert_eq!(
            parse(b"[Desktop Entry]\nName=\xff\n", "a", "C", None).unwrap_err(),
            ParseError::NotUtf8
        );
        let mut acts = format!("{head}Actions=");
        for i in 0..40 {
            acts.push_str(&format!("a{i};"));
        }
        acts.push('\n');
        for i in 0..40 {
            acts.push_str(&format!("[Desktop Action a{i}]\nName=n\nExec=p\n"));
        }
        // 41 groups: fine, and only MAX_ACTIONS are kept.
        assert_eq!(entry(&acts).unwrap().actions.len(), MAX_ACTIONS);
    }

    #[test]
    fn try_exec() {
        let t = |v: &str| {
            entry(&format!(
                "[Desktop Entry]\nType=Application\nName=x\nExec=p\nTryExec={v}\n"
            ))
            .unwrap()
        };
        assert!(
            entry("[Desktop Entry]\nType=Application\nName=x\nExec=p\n")
                .unwrap()
                .try_exec_ok(None)
        );
        assert!(t("/bin/sh").try_exec_ok(None));
        assert!(!t("/nonexistent/zzz").try_exec_ok(None));
        assert!(!t("/etc/passwd").try_exec_ok(None));
        assert!(t("sh").try_exec_ok(Some("/nonexistent:/bin:/usr/bin")));
        assert!(!t("sh").try_exec_ok(Some("/nonexistent")));
        assert!(!t("sh").try_exec_ok(None));
        assert!(!t("../bin/sh").try_exec_ok(Some("/usr/bin")));
    }

    #[test]
    fn debug_does_not_leak() {
        let marker = "SECRETMARKER123";
        let t = format!(
            "[Desktop Entry]\nType=Application\nName={marker}\nComment={marker}\n\
             Exec={marker}\nIcon={marker}\nKeywords={marker};\nActions=A;\n\
             [Desktop Action A]\nName={marker}\nExec={marker}\n"
        );
        let e = entry(&t).unwrap();
        for s in [
            format!("{e:?}"),
            format!("{:?}", e.exec),
            format!("{:?}", e.actions[0]),
        ] {
            assert!(!s.contains(marker), "{s}");
        }
        let err = format!("{:?}", entry(&t.replace("Type=Application", "Type=Link")));
        assert!(!err.contains(marker));
    }

    mod props {
        use super::*;
        use proptest::prelude::*;

        proptest! {
            #[test]
            fn arbitrary_bytes_never_panic(bytes in proptest::collection::vec(any::<u8>(), 0..2048)) {
                let _ = parse(&bytes, "a.desktop", "da_DK.UTF-8@euro", None);
            }

            #[test]
            fn line_soup_never_panics(lines in proptest::collection::vec(
                "(\\[[A-Za-z ]{0,12}\\]?|[A-Za-z\\[\\]_@.-]{0,12} ?=? ?[ -~]{0,20}|#[ -~]{0,5})", 0..40)) {
                let body = lines.join("\n");
                let _ = parse(body.as_bytes(), "a.desktop", "C", None);
                let with_head = format!("[Desktop Entry]\nType=Application\nName=x\nExec=p\n{body}");
                let _ = parse(with_head.as_bytes(), "a.desktop", "da_DK", None);
            }
        }
    }
}
