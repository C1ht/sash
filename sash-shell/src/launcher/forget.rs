// SPDX-License-Identifier: Apache-2.0

//! "Take off this list" (design 78): one file's entry removed from the standard list of
//! recent files, which other apps write too, and put back by Undo. The rest of the list
//! is kept byte for byte; it is written through a file beside it and a rename, keeping
//! its mode, on a thread of its own. Paths are the user's: never logged.

use std::{
    io::{self, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::Path,
};

use crate::recent_files::{MAX_FILE, parse};

/// `text` without the entries naming `path`, and those entries.
fn without(text: &str, path: &Path) -> (String, String) {
    let (mut kept, mut taken) = (String::with_capacity(text.len()), String::new());
    let mut rest = text;
    while let Some(start) = rest.find("<bookmark ") {
        const END: &str = "</bookmark>";
        let Some(len) = rest[start..].find(END).map(|e| e + END.len()) else {
            break;
        };
        let entry = &rest[start..start + len];
        kept.push_str(&rest[..start]);
        if parse(entry).iter().any(|f| f.path == path) {
            taken.push_str(entry);
        } else {
            kept.push_str(entry);
        }
        rest = &rest[start + len..];
    }
    kept.push_str(rest);
    (kept, taken)
}

fn rewrite(list: &Path, change: impl FnOnce(&str) -> Option<String>) -> io::Result<()> {
    // (A link would be replaced by a file: refused.)
    let meta = std::fs::symlink_metadata(list)?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return Err(io::ErrorKind::Unsupported.into());
    }
    let text = sash_ui::plain::read_text(list, MAX_FILE)?;
    let Some(new) = change(&text) else {
        return Err(io::ErrorKind::NotFound.into());
    };
    let beside = list.with_file_name(format!(".recently-used.sash-{}", std::process::id()));
    let done = (|| {
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&beside)?;
        file.write_all(new.as_bytes())?;
        file.set_permissions(std::fs::Permissions::from_mode(
            meta.permissions().mode() & 0o7777,
        ))?;
        file.sync_all()?;
        std::fs::rename(&beside, list)
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(&beside);
    }
    done
}

/// Takes `path` off the list; what `put_back` needs to undo it.
pub fn take_off(list: &Path, path: &Path) -> io::Result<String> {
    let mut entries = String::new();
    rewrite(list, |text| {
        let (kept, taken) = without(text, path);
        entries = taken;
        (!entries.is_empty()).then_some(kept)
    })?;
    Ok(entries)
}

pub fn put_back(list: &Path, entries: &str) -> io::Result<()> {
    rewrite(list, |text| {
        let end = text.rfind("</xbel>")?;
        Some(format!("{}{entries}\n{}", &text[..end], &text[end..]))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn one_file_goes_and_comes_back() {
        let dir = std::env::temp_dir().join(format!("sash-forget-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let list = dir.join("recently-used.xbel");
        let entry = |name: &str| {
            format!(
                "  <bookmark href=\"file:///tmp/{name}\" added=\"2026-11-06T10:00:00Z\" \
                 modified=\"2026-11-06T10:00:00Z\" visited=\"2026-11-06T10:00:00Z\">\n    \
                 <info><metadata owner=\"x\"/></info>\n  </bookmark>\n"
            )
        };
        let text = format!(
            "<?xml version=\"1.0\"?>\n<xbel version=\"1.0\">\n{}{}</xbel>\n",
            entry("a%20b.txt"),
            entry("c.txt")
        );
        std::fs::write(&list, &text).unwrap();
        std::fs::set_permissions(&list, std::fs::Permissions::from_mode(0o640)).unwrap();
        let entries = take_off(&list, Path::new("/tmp/a b.txt")).unwrap();
        let left = std::fs::read_to_string(&list).unwrap();
        assert!(!left.contains("a%20b") && left.contains("c.txt"));
        assert!(left.starts_with("<?xml") && left.ends_with("</xbel>\n"));
        let mode = std::fs::metadata(&list).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o640);
        assert!(take_off(&list, Path::new("/tmp/none")).is_err());
        put_back(&list, &entries).unwrap();
        assert_eq!(parse(&std::fs::read_to_string(&list).unwrap()).len(), 2);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 1);
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
