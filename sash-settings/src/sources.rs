// SPDX-License-Identifier: Apache-2.0

//! What the pickers offer: keyboard layouts from xkb's list, wallpapers found on disk.
//! File names are shown as client text (they can hold anything) and never printed.
//! Also what the Storage and About pages show (docs/settings-investigation.md, S1):
//! the drives' size and free space, and this computer's name, system, processor,
//! memory, graphics and kernel, read from /proc, /sys and /etc with size caps.

use std::path::{Path, PathBuf};

use sash_text::ClientText;

/// xkb's layout list (Debian: xkb-data).
const XKB_LIST: &str = "/usr/share/X11/xkb/rules/evdev.lst";
/// The list is never read past this size.
const MAX_LIST: u64 = 1024 * 1024;
/// Wallpapers looked for at most, and how deep.
const MAX_WALLPAPERS: usize = 96;
const MAX_DEPTH: usize = 3;

/// A keyboard layout: its xkb name and description.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub code: String,
    pub description: String,
}

/// The "! layout" section of an evdev.lst file.
pub fn parse_layouts(text: &str) -> Vec<Layout> {
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        if let Some(section) = line.strip_prefix("! ") {
            inside = section.trim() == "layout";
            continue;
        }
        if !inside {
            continue;
        }
        let line = line.trim();
        let Some((code, description)) = line.split_once(char::is_whitespace) else {
            continue;
        };
        let valid = !code.is_empty()
            && code.len() <= 16
            && code
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_');
        if valid {
            out.push(Layout {
                code: code.to_owned(),
                description: description.trim().to_owned(),
            });
        }
    }
    out
}

pub fn layouts() -> Vec<Layout> {
    match std::fs::metadata(XKB_LIST) {
        Ok(m) if m.len() <= MAX_LIST => std::fs::read_to_string(XKB_LIST)
            .map(|t| parse_layouts(&t))
            .unwrap_or_default(),
        _ => Vec::new(),
    }
}

/// The system's wallpaper folders.
const SYSTEM_FOLDERS: [&str; 2] = ["/usr/share/backgrounds", "/usr/share/wallpapers"];

/// Whether a found picture is the system's (in SYSTEM_FOLDERS), not the user's own.
pub fn is_system(path: &str) -> bool {
    SYSTEM_FOLDERS.iter().any(|d| {
        path.strip_prefix(d)
            .is_some_and(|rest| rest.starts_with('/'))
    })
}

/// A wallpaper file: its path and the name shown.
pub struct Wallpaper {
    pub path: String,
    pub name: ClientText,
}

/// The pictures a wallpaper can be (JPEG, PNG and SVG): first the user's own, in
/// ~/Pictures and ~/Downloads, newest first; then the system's, in
/// /usr/share/backgrounds and /usr/share/wallpapers, by path. At most MAX_WALLPAPERS,
/// MAX_DEPTH deep; links are not followed.
pub fn wallpapers() -> Vec<Wallpaper> {
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute());
    let own: Vec<PathBuf> = home
        .map(|h| vec![h.join("Pictures"), h.join("Downloads")])
        .unwrap_or_default();
    let system = SYSTEM_FOLDERS.map(PathBuf::from);
    wallpapers_in(&own, &system)
}

/// `wallpapers` over the given folders (tests).
pub fn wallpapers_in(own: &[PathBuf], system: &[PathBuf]) -> Vec<Wallpaper> {
    let mut mine = Vec::new();
    for root in own {
        walk(root, 0, &mut mine);
    }
    let modified = |p: &Path| {
        std::fs::metadata(p)
            .and_then(|m| m.modified())
            .unwrap_or(std::time::UNIX_EPOCH)
    };
    let mut mine: Vec<(std::time::SystemTime, PathBuf)> =
        mine.into_iter().map(|p| (modified(&p), p)).collect();
    mine.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let mut theirs = Vec::new();
    for root in system {
        walk(root, 0, &mut theirs);
    }
    theirs.sort();
    let mut found: Vec<PathBuf> = mine.into_iter().map(|(_, p)| p).collect();
    found.extend(theirs);
    let mut seen = std::collections::HashSet::new();
    found.retain(|p| seen.insert(p.clone()));
    found
        .into_iter()
        .filter_map(|p| {
            let path = p.to_str()?.to_owned();
            // The settings protocol takes paths without control characters.
            if path.chars().any(char::is_control) {
                return None;
            }
            let name = ClientText::new(p.file_name()?.to_string_lossy().as_bytes());
            Some(Wallpaper { path, name })
        })
        .take(MAX_WALLPAPERS)
        .collect()
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    if depth > MAX_DEPTH || out.len() >= MAX_WALLPAPERS * 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        // file_type does not follow links: a link is neither a dir nor a file here.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() {
            walk(&path, depth + 1, out);
        } else if kind.is_file() {
            let lower = path.to_string_lossy().to_ascii_lowercase();
            if sash_ui::wallpaper::is_picture(&lower) {
                out.push(path);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_layout_section() {
        let text = "! model\n  pc105 Generic\n! layout\n  us   English (US)\n  dk  Danish\n  BAD Nope\n! variant\n  intl us: International\n";
        let l = parse_layouts(text);
        assert_eq!(
            l,
            vec![
                Layout {
                    code: "us".into(),
                    description: "English (US)".into()
                },
                Layout {
                    code: "dk".into(),
                    description: "Danish".into()
                },
            ]
        );
    }
}

#[cfg(test)]
mod wallpaper_tests {
    use super::*;

    #[test]
    fn own_pictures_first_newest_first_then_the_systems() {
        let root = std::env::temp_dir().join(format!("sash-wallpapers-{}", std::process::id()));
        let (pics, sys) = (root.join("Pictures"), root.join("system"));
        std::fs::create_dir_all(pics.join("trip")).unwrap();
        std::fs::create_dir_all(&sys).unwrap();
        // Modification times set outright (a coarse-timestamp filesystem cannot swap
        // the order).
        let write = |p: PathBuf, secs: u64| {
            std::fs::write(&p, b"x").unwrap();
            std::fs::File::options()
                .write(true)
                .open(&p)
                .unwrap()
                .set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(secs))
                .unwrap();
        };
        write(sys.join("b.png"), 3_000);
        write(sys.join("a.svg"), 1_000);
        write(sys.join("notes.txt"), 1_000);
        write(pics.join("old.JPG"), 1_000_000);
        write(pics.join("trip").join("new.jpeg"), 2_000_000);
        let found: Vec<String> =
            wallpapers_in(std::slice::from_ref(&pics), std::slice::from_ref(&sys))
                .into_iter()
                .map(|w| w.path)
                .collect();
        let want: Vec<String> = [
            pics.join("trip/new.jpeg"),
            pics.join("old.JPG"),
            sys.join("a.svg"),
            sys.join("b.png"),
        ]
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
        assert_eq!(found, want);
        std::fs::remove_dir_all(&root).unwrap();
    }
}

/// A drive's size and the space left for the user, in bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Volume {
    /// "System drive" or "Home".
    pub title: &'static str,
    pub total: u64,
    pub free: u64,
}

fn usage(path: &Path, title: &'static str) -> Option<Volume> {
    let s = nix::sys::statvfs::statvfs(path).ok()?;
    let block = s.fragment_size();
    Some(Volume {
        title,
        total: s.blocks().saturating_mul(block),
        free: s.blocks_available().saturating_mul(block),
    })
}

/// The system drive ("/") and, when it is another drive, the home folder's.
pub fn volumes() -> Vec<Volume> {
    use std::os::unix::fs::MetadataExt;
    let mut out: Vec<Volume> = usage(Path::new("/"), "System drive").into_iter().collect();
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .filter(|h| h.is_absolute());
    if let Some(home) = home {
        let apart = match (std::fs::metadata("/"), std::fs::metadata(&home)) {
            (Ok(a), Ok(b)) => a.dev() != b.dev(),
            _ => false,
        };
        if apart {
            out.extend(usage(&home, "Home"));
        }
    }
    out
}

/// This computer, as the About page says it (each None when it cannot be read).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct About {
    pub name: Option<String>,
    pub system: Option<String>,
    pub processor: Option<String>,
    pub memory: Option<u64>,
    pub graphics: Vec<&'static str>,
    pub kernel: Option<String>,
}

/// Reads at most `cap` bytes of a text file.
fn small(path: &Path, cap: u64) -> Option<String> {
    use std::io::Read;
    let mut out = String::new();
    std::fs::File::open(path)
        .ok()?
        .take(cap)
        .read_to_string(&mut out)
        .ok()?;
    Some(out)
}

/// One line of printable text, at most 128 characters (these files are the system's,
/// but nothing read is trusted to be tidy).
fn tidy(text: &str) -> Option<String> {
    let t: String = text
        .trim()
        .chars()
        .filter(|c| !c.is_control())
        .take(128)
        .collect();
    let t = t.split_whitespace().collect::<Vec<_>>().join(" ");
    (!t.is_empty()).then_some(t)
}

/// os-release's PRETTY_NAME (quotes removed).
pub fn pretty_name(os_release: &str) -> Option<String> {
    let line = os_release
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))?;
    tidy(line.trim().trim_matches(['"', '\'']))
}

/// cpuinfo's first "model name", and how many processors it lists.
pub fn processor(cpuinfo: &str) -> Option<String> {
    let model = cpuinfo.lines().find_map(|l| {
        let (key, value) = l.split_once(':')?;
        (key.trim() == "model name" || key.trim() == "Model").then_some(value)
    })?;
    let count = cpuinfo
        .lines()
        .filter(|l| {
            l.split_once(':')
                .is_some_and(|(k, _)| k.trim() == "processor")
        })
        .count();
    let model = tidy(model)?;
    Some(if count > 1 {
        format!("{model} \u{00d7} {count}")
    } else {
        model
    })
}

/// meminfo's MemTotal, in bytes.
pub fn memory(meminfo: &str) -> Option<u64> {
    let line = meminfo.lines().find_map(|l| l.strip_prefix("MemTotal:"))?;
    let kb: u64 = line.trim().strip_suffix("kB")?.trim().parse().ok()?;
    kb.checked_mul(1024)
}

/// A graphics maker from its PCI vendor id (the ones a desktop meets; others unnamed).
pub fn graphics_vendor(id: &str) -> Option<&'static str> {
    match id.trim() {
        "0x10de" => Some("NVIDIA"),
        "0x1002" => Some("AMD"),
        "0x8086" => Some("Intel"),
        "0x1af4" => Some("Virtio"),
        _ => None,
    }
}

/// This computer, read from the files under `root` ("/" outside tests).
pub fn about(root: &Path) -> About {
    let read = |p: &str, cap| small(&root.join(p), cap);
    let mut graphics = Vec::new();
    for n in 0..8 {
        if let Some(v) = read(&format!("sys/class/drm/card{n}/device/vendor"), 16)
            .as_deref()
            .and_then(graphics_vendor)
            && !graphics.contains(&v)
        {
            graphics.push(v);
        }
    }
    About {
        name: read("proc/sys/kernel/hostname", 256)
            .as_deref()
            .and_then(tidy),
        system: read("etc/os-release", 16 * 1024)
            .or_else(|| read("usr/lib/os-release", 16 * 1024))
            .as_deref()
            .and_then(pretty_name),
        processor: read("proc/cpuinfo", 1024 * 1024)
            .as_deref()
            .and_then(processor),
        memory: read("proc/meminfo", 16 * 1024).as_deref().and_then(memory),
        graphics,
        kernel: read("proc/sys/kernel/osrelease", 256)
            .as_deref()
            .and_then(tidy),
    }
}

/// Bytes as people read them: decimal units, one decimal under 100 ("4.2 GB", "512 GB").
pub fn size(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["bytes", "kB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} bytes")
    } else if value < 100.0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// Memory as it is sold: whole gibibytes, rounded up, written "GB" ("32 GB").
pub fn memory_size(bytes: u64) -> String {
    let gib = bytes.div_ceil(1 << 30);
    format!("{gib} GB")
}

#[cfg(test)]
mod system_tests {
    use super::*;

    #[test]
    fn the_computer_from_its_files() {
        let dir = std::env::temp_dir().join(format!("sash-about-{}", std::process::id()));
        let put = |p: &str, text: &str| {
            let path = dir.join(p);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, text).unwrap();
        };
        put("proc/sys/kernel/hostname", "desk\n");
        put(
            "etc/os-release",
            "NAME=\"Debian\"\nPRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\n",
        );
        put(
            "proc/cpuinfo",
            "processor\t: 0\nmodel name\t: Made-up CPU 8000\nprocessor\t: 1\nmodel name\t: Made-up CPU 8000\n",
        );
        put(
            "proc/meminfo",
            "MemTotal:       32768000 kB\nMemFree: 1 kB\n",
        );
        put("sys/class/drm/card0/device/vendor", "0x10de\n");
        put("sys/class/drm/card1/device/vendor", "0x9999\n");
        put("proc/sys/kernel/osrelease", "6.12.0-1-amd64\n");
        let a = about(&dir);
        assert_eq!(a.name.as_deref(), Some("desk"));
        assert_eq!(a.system.as_deref(), Some("Debian GNU/Linux 13 (trixie)"));
        assert_eq!(a.processor.as_deref(), Some("Made-up CPU 8000 \u{00d7} 2"));
        assert_eq!(a.memory.map(memory_size).as_deref(), Some("32 GB"));
        assert_eq!(a.graphics, ["NVIDIA"]);
        assert_eq!(a.kernel.as_deref(), Some("6.12.0-1-amd64"));
        // Nothing there: nothing said, no panic.
        assert_eq!(about(&dir.join("missing")), About::default());
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(pretty_name("PRETTY_NAME=\n"), None);
        assert_eq!(tidy("  a\u{0007}b \t c "), Some("ab c".into()));
        assert_eq!(memory("MemTotal: lots"), None);
    }

    #[test]
    fn sizes_read_plainly() {
        assert_eq!(size(512), "512 bytes");
        assert_eq!(size(4_200_000_000), "4.2 GB");
        assert_eq!(size(512_000_000_000), "512 GB");
        assert_eq!(size(2_000_000_000_000), "2.0 TB");
        assert!(!volumes().is_empty(), "the system drive is always there");
    }
}
