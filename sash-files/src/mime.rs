// SPDX-License-Identifier: Apache-2.0

//! A file's type from its name, by shared-mime-info's globs2 (the freedesktop
//! Shared MIME-info Database, read from /usr/share/mime only, root-owned like the
//! icons). Only names are matched (no content sniffing): literal names, "*.ext"
//! suffixes and other simple "*" patterns; patterns with [] or ? are skipped. The
//! type's icon name and its description (the <comment> without a language) come from
//! the same database.

use std::{
    collections::HashMap,
    path::{Path, PathBuf},
};

/// The database's files are never read past this size.
const MAX_FILE: u64 = 4 * 1024 * 1024;

pub const FOLDER: &str = "inode/directory";
pub const UNKNOWN: &str = "application/octet-stream";

struct Glob {
    weight: u32,
    mime: String,
    /// The pattern's length (a longer pattern wins a tie, per the spec).
    len: usize,
}

#[derive(Default)]
pub struct Mime {
    dir: PathBuf,
    /// Lower-cased literal names, and lower-cased suffixes after "*".
    literal: HashMap<String, Glob>,
    suffix: HashMap<String, Glob>,
    /// Case-sensitive ones (the "cs" flag): as written.
    literal_cs: HashMap<String, Glob>,
    suffix_cs: HashMap<String, Glob>,
    /// Other "*" patterns (prefix*, *infix*): (pattern, glob), checked in order.
    other: Vec<(String, Glob)>,
    generic: HashMap<String, String>,
    comments: std::cell::RefCell<HashMap<String, Option<String>>>,
}

impl Mime {
    /// The system's database.
    pub fn system() -> Self {
        Self::load(Path::new("/usr/share/mime"))
    }

    /// The database in `dir` (tests use a made-up one).
    pub fn load(dir: &Path) -> Self {
        let mut m = Mime {
            dir: dir.to_owned(),
            ..Mime::default()
        };
        if let Some(text) = read_capped(&dir.join("globs2")) {
            for line in text.lines() {
                m.add_line(line);
            }
        }
        if let Some(text) = read_capped(&dir.join("generic-icons")) {
            for line in text.lines() {
                if let Some((mime, icon)) = line.split_once(':') {
                    m.generic.insert(mime.to_owned(), icon.to_owned());
                }
            }
        }
        m
    }

    fn add_line(&mut self, line: &str) {
        if line.starts_with('#') {
            return;
        }
        let mut parts = line.splitn(4, ':');
        let (Some(weight), Some(mime), Some(pattern)) = (parts.next(), parts.next(), parts.next())
        else {
            return;
        };
        let cs = parts
            .next()
            .is_some_and(|f| f.split(',').any(|f| f == "cs"));
        let Ok(weight) = weight.parse::<u32>() else {
            return;
        };
        if pattern.is_empty() || pattern.contains(['[', '?']) || pattern == "__NOGLOBS__" {
            return;
        }
        let glob = Glob {
            weight,
            mime: mime.to_owned(),
            len: pattern.len(),
        };
        let keep = |map: &mut HashMap<String, Glob>, key: String, glob: Glob| {
            let better = map
                .get(&key)
                .is_none_or(|old| (glob.weight, glob.len) > (old.weight, old.len));
            if better {
                map.insert(key, glob);
            }
        };
        let stars = pattern.matches('*').count();
        if stars == 0 {
            if cs {
                keep(&mut self.literal_cs, pattern.to_owned(), glob);
            } else {
                keep(&mut self.literal, pattern.to_lowercase(), glob);
            }
        } else if stars == 1 && pattern.starts_with('*') {
            let rest = &pattern[1..];
            if cs {
                keep(&mut self.suffix_cs, rest.to_owned(), glob);
            } else {
                keep(&mut self.suffix, rest.to_lowercase(), glob);
            }
        } else if !cs && self.other.len() < 4096 {
            self.other.push((pattern.to_lowercase(), glob));
        }
    }

    /// The type of a file called `name` (UNKNOWN when nothing matches).
    pub fn of_name(&self, name: &str) -> &str {
        fn better<'a>(best: &mut Option<&'a Glob>, g: Option<&'a Glob>) {
            if let Some(g) = g
                && best.is_none_or(|b| (g.weight, g.len) > (b.weight, b.len))
            {
                *best = Some(g);
            }
        }
        let lower = name.to_lowercase();
        let mut best: Option<&Glob> = None;
        better(&mut best, self.literal_cs.get(name));
        better(&mut best, self.literal.get(&lower));
        // Every suffix of the name ("*.tar.gz" and "*.gz" both get their chance).
        for (i, _) in name.char_indices() {
            better(&mut best, self.suffix_cs.get(&name[i..]));
        }
        for (i, _) in lower.char_indices() {
            better(&mut best, self.suffix.get(&lower[i..]));
        }
        if best.is_none() {
            for (pattern, glob) in &self.other {
                if star_match(pattern, &lower) {
                    better(&mut best, Some(glob));
                }
            }
        }
        best.map_or(UNKNOWN, |g| g.mime.as_str())
    }

    /// The icon names to try for `mime`, best first: the type's own ("image-png"),
    /// the database's generic icon, then the media's generic ("image-x-generic").
    pub fn icons(&self, mime: &str) -> Vec<String> {
        if mime == FOLDER {
            return vec!["folder".into()];
        }
        let mut out = vec![mime.replace('/', "-")];
        if let Some(g) = self.generic.get(mime) {
            out.push(g.clone());
        }
        let media = mime.split('/').next().unwrap_or("");
        let generic = match media {
            "text" | "image" | "audio" | "video" | "font" => format!("{media}-x-generic"),
            _ => "application-x-generic".into(),
        };
        if !out.contains(&generic) {
            out.push(generic);
        }
        if !out.iter().any(|n| n == "text-x-generic") {
            out.push("text-x-generic".into());
        }
        out
    }

    /// The type's description ("PNG image"), from its database file; None when the
    /// database does not have it.
    pub fn describe(&self, mime: &str) -> Option<String> {
        if let Some(known) = self.comments.borrow().get(mime) {
            return known.clone();
        }
        let valid = mime.split_once('/').is_some_and(|(a, b)| {
            !a.is_empty()
                && !b.is_empty()
                && mime
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || "/+-._".contains(c))
                && !mime.contains("..")
        });
        let comment = valid
            .then(|| read_capped(&self.dir.join(format!("{mime}.xml"))))
            .flatten()
            .and_then(|xml| comment(&xml));
        self.comments
            .borrow_mut()
            .insert(mime.to_owned(), comment.clone());
        comment
    }
}

/// The first <comment> with no xml:lang, entities for &amp; &lt; &gt; &quot; &apos;
/// decoded.
fn comment(xml: &str) -> Option<String> {
    let mut rest = xml;
    while let Some(start) = rest.find("<comment") {
        rest = &rest[start + "<comment".len()..];
        let end = rest.find('>')?;
        let attributes = &rest[..end];
        let body_end = rest.find("</comment>")?;
        if !attributes.contains("xml:lang") && end < body_end {
            let text = &rest[end + 1..body_end];
            return Some(
                text.replace("&lt;", "<")
                    .replace("&gt;", ">")
                    .replace("&quot;", "\"")
                    .replace("&apos;", "'")
                    .replace("&amp;", "&")
                    .chars()
                    .take(128)
                    .collect(),
            );
        }
        rest = &rest[body_end..];
    }
    None
}

/// A glob with "*" only, against an already lower-cased name.
fn star_match(pattern: &str, name: &str) -> bool {
    let parts: Vec<&str> = pattern.split('*').collect();
    let mut at = 0;
    for (i, part) in parts.iter().enumerate() {
        if i == 0 {
            if !name.starts_with(part) {
                return false;
            }
            at = part.len();
        } else if i == parts.len() - 1 {
            return name.len() >= at + part.len() && name[at..].ends_with(part);
        } else {
            match name[at..].find(part) {
                Some(p) => at += p + part.len(),
                None => return false,
            }
        }
    }
    at == name.len()
}

fn read_capped(path: &Path) -> Option<String> {
    let meta = std::fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE {
        return None;
    }
    std::fs::read_to_string(path).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn db(tag: &str) -> (Mime, PathBuf) {
        let dir =
            std::env::temp_dir().join(format!("sash-files-mime-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("image")).unwrap();
        std::fs::write(
            dir.join("globs2"),
            "# a comment\n\
             50:image/png:*.png\n\
             50:application/gzip:*.gz\n\
             60:application/x-compressed-tar:*.tar.gz\n\
             50:text/x-readme:README*\n\
             50:text/x-makefile:Makefile:cs\n\
             50:text/x-c:*.c:cs\n\
             50:text/x-c++:*.C:cs\n\
             50:text/x-chdr:*.[ch]\n\
             broken line\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("generic-icons"),
            "application/gzip:package-x-generic\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("image/png.xml"),
            "<mime-type type=\"image/png\"><comment xml:lang=\"da\">PNG-billede</comment>\
             <comment>PNG &amp; image</comment></mime-type>",
        )
        .unwrap();
        (Mime::load(&dir), dir)
    }

    #[test]
    fn names_to_types() {
        let (m, dir) = db("names");
        assert_eq!(m.of_name("Scan.PNG"), "image/png");
        assert_eq!(m.of_name("a.tar.gz"), "application/x-compressed-tar");
        assert_eq!(m.of_name("a.gz"), "application/gzip");
        assert_eq!(m.of_name("README.md"), "text/x-readme");
        assert_eq!(m.of_name("Makefile"), "text/x-makefile");
        assert_eq!(m.of_name("makefile"), UNKNOWN);
        assert_eq!(m.of_name("x.c"), "text/x-c");
        assert_eq!(m.of_name("x.C"), "text/x-c++");
        assert_eq!(m.of_name("x.h"), UNKNOWN, "[] patterns are skipped");
        assert_eq!(m.of_name(""), UNKNOWN);
        assert_eq!(m.of_name("\u{202e}gnp.exe"), UNKNOWN);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn icons_and_descriptions() {
        let (m, dir) = db("icons");
        assert_eq!(
            m.icons("application/gzip"),
            [
                "application-gzip",
                "package-x-generic",
                "application-x-generic",
                "text-x-generic"
            ]
        );
        assert_eq!(m.icons(FOLDER), ["folder"]);
        assert_eq!(m.describe("image/png").as_deref(), Some("PNG & image"));
        assert_eq!(m.describe("image/none"), None);
        assert_eq!(m.describe("../../etc/passwd"), None);
        assert_eq!(m.describe("image/../../x"), None);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_system_database_when_there() {
        let m = Mime::system();
        if !Path::new("/usr/share/mime/globs2").exists() {
            eprintln!("skipped: /usr/share/mime/globs2 not installed");
            return;
        }
        assert_eq!(m.of_name("photo.jpg"), "image/jpeg");
        assert_eq!(m.of_name("notes.txt"), "text/plain");
        assert!(m.describe("image/jpeg").is_some());
    }
}
