// SPDX-License-Identifier: Apache-2.0

//! Files on the clipboard and in drags: text/uri-list (RFC 2483) and GNOME's
//! x-special/gnome-copied-files ("copy" or "cut", then the URIs), the formats other
//! file managers read. Parsing takes what other clients sent, which is untrusted:
//! only local `file://` URIs (no host, or "localhost") with an absolute path, percent-
//! decoded to bytes (names need not be UTF-8), never a NUL, at most MAX_URIS; anything
//! else is skipped.

use std::{
    ffi::OsString,
    os::unix::ffi::{OsStrExt, OsStringExt},
    path::{Path, PathBuf},
};

/// The most paths one paste or drop takes.
pub const MAX_URIS: usize = 10_000;

pub const URI_LIST: &str = "text/uri-list";
pub const GNOME_COPIED: &str = "x-special/gnome-copied-files";

/// A path as a file:// URI: every byte outside RFC 3986's unreserved set and "/" is
/// escaped.
pub fn to_uri(path: &Path) -> String {
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"-._~/".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// text/uri-list for `paths` (CRLF line ends, as the RFC says).
pub fn uri_list(paths: &[PathBuf]) -> Vec<u8> {
    let mut out = String::new();
    for p in paths {
        out.push_str(&to_uri(p));
        out.push_str("\r\n");
    }
    out.into_bytes()
}

/// x-special/gnome-copied-files for `paths`.
pub fn gnome_copied(paths: &[PathBuf], cut: bool) -> Vec<u8> {
    let mut out = String::from(if cut { "cut" } else { "copy" });
    for p in paths {
        out.push('\n');
        out.push_str(&to_uri(p));
    }
    out.into_bytes()
}

/// One URI to a local path, or None.
pub fn from_uri(uri: &str) -> Option<PathBuf> {
    let rest = uri.strip_prefix("file://")?;
    let rest = match rest.strip_prefix("localhost") {
        Some(r) if r.starts_with('/') => r,
        _ => rest,
    };
    if !rest.starts_with('/') {
        return None; // a host other than this one, or no path
    }
    // A query or fragment has no meaning for a file.
    if rest.contains(['?', '#']) {
        return None;
    }
    let b = rest.as_bytes();
    let mut bytes = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let hex = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            bytes.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            bytes.push(b[i]);
            i += 1;
        }
    }
    if bytes.contains(&0) {
        return None;
    }
    // No "." or ".." segment (a path is taken as written, never walked out of);
    // checked on the bytes, as Path::components drops a "." in the middle.
    if bytes
        .split(|&b| b == b'/')
        .any(|seg| seg == b"." || seg == b"..")
    {
        return None;
    }
    Some(PathBuf::from(OsString::from_vec(bytes)))
}

/// The paths in text/uri-list bytes (comments and other URIs skipped).
pub fn parse_uri_list(bytes: &[u8]) -> Vec<PathBuf> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        return Vec::new();
    };
    text.lines()
        .map(|l| l.trim_end_matches('\r'))
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .filter_map(from_uri)
        .take(MAX_URIS)
        .collect()
}

/// The paths in x-special/gnome-copied-files bytes, and whether they were cut.
pub fn parse_gnome_copied(bytes: &[u8]) -> Option<(Vec<PathBuf>, bool)> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut lines = text.lines().map(|l| l.trim_end_matches('\r'));
    let cut = match lines.next()? {
        "cut" => true,
        "copy" => false,
        _ => return None,
    };
    let paths: Vec<PathBuf> = lines
        .filter(|l| !l.is_empty())
        .filter_map(from_uri)
        .take(MAX_URIS)
        .collect();
    Some((paths, cut))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_any_name() {
        for name in [
            b"/home/alex/Notes.txt".to_vec(),
            b"/home/alex/a b%c#d?e.txt".to_vec(),
            b"/tmp/\xff\xfe odd".to_vec(),
            "/home/alex/æøå/日本.txt".as_bytes().to_vec(),
        ] {
            let path = PathBuf::from(OsString::from_vec(name));
            let uri = to_uri(&path);
            assert!(uri.is_ascii());
            assert_eq!(from_uri(&uri), Some(path));
        }
    }

    #[test]
    fn only_local_absolute_files() {
        assert_eq!(from_uri("file:///home/a"), Some(PathBuf::from("/home/a")));
        assert_eq!(
            from_uri("file://localhost/home/a"),
            Some(PathBuf::from("/home/a"))
        );
        for bad in [
            "http://example.com/a",
            "file://otherhost/home/a",
            "file:relative",
            "file://",
            "/home/a",
            "file:///a%00b",
            "file:///a%zz",
            "file:///a%4",
            "file:///home/a/../../etc/passwd",
            "file:///home/./a",
            "file:///a?x",
            "file:///a#frag",
            "file://localhostevil/a",
        ] {
            assert_eq!(from_uri(bad), None, "{bad}");
        }
    }

    #[test]
    fn lists_parse_and_skip() {
        let list = b"# a comment\r\nfile:///a\r\nhttp://x/y\r\n\r\nfile:///b%20c\r\n";
        assert_eq!(
            parse_uri_list(list),
            [PathBuf::from("/a"), PathBuf::from("/b c")]
        );
        assert!(parse_uri_list(b"\xff\xfe").is_empty());
        let made = uri_list(&[PathBuf::from("/x y"), PathBuf::from("/z")]);
        assert_eq!(made, b"file:///x%20y\r\nfile:///z\r\n");
        assert_eq!(parse_uri_list(&made).len(), 2);
        let g = gnome_copied(&[PathBuf::from("/x")], true);
        assert_eq!(g, b"cut\nfile:///x");
        assert_eq!(
            parse_gnome_copied(&g),
            Some((vec![PathBuf::from("/x")], true))
        );
        assert_eq!(parse_gnome_copied(b"move\nfile:///x"), None);
        let many: String = (0..MAX_URIS + 5)
            .map(|i| format!("file:///f{i}\n"))
            .collect();
        assert_eq!(parse_uri_list(many.as_bytes()).len(), MAX_URIS);
    }

    #[test]
    fn garbage_never_panics() {
        // A small deterministic fuzz: every prefix of hostile inputs.
        let inputs: [&[u8]; 4] = [
            b"file:///%%%%%\r\n%\xff\nfile://\x00/\r",
            b"cut\nfile:///\xc3\x28\nfile:///ok",
            &[b'%'; 300],
            b"\r\n\r\n#\nfile:///a%2",
        ];
        for input in inputs {
            for end in 0..=input.len() {
                let _ = parse_uri_list(&input[..end]);
                let _ = parse_gnome_copied(&input[..end]);
            }
        }
    }
}
