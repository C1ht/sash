// SPDX-License-Identifier: Apache-2.0

//! The fonts: Manrope, embedded, and a fixed list of fallback fonts read from
//! /usr/share/fonts (Debian 13 package paths) when first needed. Fallback fonts are
//! never bundled or downloaded.

use std::ffi::c_void;

use swash::{CacheKey, FontRef};

/// Manrope (SIL OFL 1.1, fonts/OFL.txt), a variable font with a weight axis.
pub static MANROPE: &[u8] = include_bytes!("../fonts/Manrope[wght].ttf");

/// DM Sans (SIL OFL 1.1, fonts/OFL-DMSans.txt), a variable font with optical size
/// and weight axes: the lock screen's typeface (owner, 2026-12-14).
pub static DM_SANS: &[u8] = include_bytes!("../fonts/DMSans[opsz,wght].ttf");

/// JetBrains Mono (SIL OFL 1.1, fonts/OFL-JetBrainsMono.txt), a variable monospaced
/// font with a weight axis (100 to 800): the Text Editor's text (owner, 2026-12-14).
pub static JETBRAINS_MONO: &[u8] = include_bytes!("../fonts/JetBrainsMono[wght].ttf");

/// The fallback fonts, in the order they are tried after Manrope (owner, after M14
/// step 1): script fonts, CJK, colour emoji, then DejaVu Sans last. For an emoji
/// cluster Noto Color Emoji is tried first. (name, Debian package path, face index).
pub const FALLBACK: [(&str, &str, u32); 7] = [
    (
        "Noto Sans",
        "/usr/share/fonts/truetype/noto/NotoSans-Regular.ttf",
        0,
    ),
    (
        "Noto Sans Hebrew",
        "/usr/share/fonts/truetype/noto/NotoSansHebrew-Regular.ttf",
        0,
    ),
    (
        "Noto Sans Arabic",
        "/usr/share/fonts/truetype/noto/NotoSansArabic-Regular.ttf",
        0,
    ),
    (
        "Noto Sans Devanagari",
        "/usr/share/fonts/truetype/noto/NotoSansDevanagari-Regular.ttf",
        0,
    ),
    (
        // Face 0 of the collection: Noto Sans CJK JP.
        "Noto Sans CJK",
        "/usr/share/fonts/opentype/noto/NotoSansCJK-Regular.ttc",
        0,
    ),
    (
        "Noto Color Emoji",
        "/usr/share/fonts/truetype/noto/NotoColorEmoji.ttf",
        0,
    ),
    (
        "DejaVu Sans",
        "/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf",
        0,
    ),
];

/// Where Noto Color Emoji is when it is not at Debian's path: Arch's noto-fonts-emoji
/// (the development platform). The emoji picker draws nothing without it.
const EMOJI_ELSEWHERE: &str = "/usr/share/fonts/noto/NotoColorEmoji.ttf";

/// At most this many fallback fonts (owner, after M14 step 1).
pub const MAX_FALLBACK: usize = 8;
const _: () = assert!(FALLBACK.len() <= MAX_FALLBACK);

/// Index of Noto Color Emoji in the font list (Manrope is 0).
pub(crate) const EMOJI: usize = 6;
/// Index of DM Sans: after every fallback slot, so their indices never move.
pub(crate) const DM_SANS_INDEX: usize = 1 + MAX_FALLBACK;
/// Index of JetBrains Mono: after DM Sans.
pub(crate) const MONO_INDEX: usize = DM_SANS_INDEX + 1;

/// The font a family starts with.
pub(crate) fn primary(family: crate::Family) -> usize {
    match family {
        crate::Family::Manrope => 0,
        crate::Family::DmSans => DM_SANS_INDEX,
        crate::Family::JetBrainsMono => MONO_INDEX,
    }
}
/// A font file larger than this is not read (the largest, Noto Sans CJK, is 19.5 MB).
const MAX_FONT_FILE: u64 = 64 * 1024 * 1024;

/// A font's file and where its table directory is.
pub(crate) struct FontData {
    pub name: &'static str,
    data: Data,
    offset: u32,
    key: CacheKey,
    /// The font has a weight axis (Manrope, DM Sans).
    pub variable: bool,
    /// The font has an optical size axis (DM Sans): set from the text size.
    pub optical: bool,
}

enum Data {
    Static(&'static [u8]),
    /// A fallback font file mapped read-only (owner, 2026-12-20): the pages are the
    /// page cache's, shared by every process that maps the same file, instead of a
    /// private copy in each (Noto Sans CJK is about 20 MB).
    Mapped(Mapping),
    /// A file read into memory (not root's, or the mapping failed).
    Read(Vec<u8>),
}

impl Data {
    fn bytes(&self) -> &[u8] {
        match self {
            Data::Static(b) => b,
            Data::Mapped(m) => m.bytes(),
            Data::Read(b) => b.as_slice(),
        }
    }
}

unsafe extern "C" {
    fn mmap(addr: *mut c_void, len: usize, prot: i32, flags: i32, fd: i32, off: i64)
    -> *mut c_void;
    fn munmap(addr: *mut c_void, len: usize) -> i32;
}

const PROT_READ: i32 = 1;
const MAP_PRIVATE: i32 = 2;
const MAP_FAILED: *mut c_void = !0usize as *mut c_void;

/// A whole file mapped read-only and private, unmapped when dropped.
struct Mapping {
    ptr: *const u8,
    len: usize,
}

// SAFETY: the mapping is read-only and owned by this value alone; nothing writes it.
unsafe impl Send for Mapping {}
// SAFETY: as above, shared reads of read-only memory.
unsafe impl Sync for Mapping {}

impl Mapping {
    /// Maps `file` (`len` bytes, not empty). Only root-owned files nobody else may
    /// write are mapped (the package's own files, replaced by rename on an upgrade,
    /// so a mapping never sees them change); anything else is read as before.
    fn new(file: &std::fs::File, len: usize) -> Option<Self> {
        use std::os::fd::AsRawFd;
        if len == 0 {
            return None;
        }
        // SAFETY: a fresh read-only private mapping of a whole open file; the result
        // is checked before use and unmapped exactly once in Drop.
        let ptr = unsafe {
            mmap(
                std::ptr::null_mut(),
                len,
                PROT_READ,
                MAP_PRIVATE,
                file.as_raw_fd(),
                0,
            )
        };
        (ptr != MAP_FAILED && !ptr.is_null()).then_some(Self {
            ptr: ptr as *const u8,
            len,
        })
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: `ptr` maps `len` readable bytes for as long as `self` lives.
        unsafe { std::slice::from_raw_parts(self.ptr, self.len) }
    }
}

impl Drop for Mapping {
    fn drop(&mut self) {
        // SAFETY: the mapping made in `new`, unmapped once.
        unsafe { munmap(self.ptr as *mut c_void, self.len) };
    }
}

impl FontData {
    fn new(name: &'static str, data: Data, index: u32) -> Option<Self> {
        let bytes = data.bytes();
        let font = FontRef::from_index(bytes, index as usize)?;
        let (offset, key) = (font.offset, font.key);
        let has = |tag: &[u8; 4]| {
            font.variations()
                .any(|v| v.tag() == swash::tag_from_bytes(tag))
        };
        let (variable, optical) = (has(b"wght"), has(b"opsz"));
        Some(Self {
            name,
            data,
            offset,
            key,
            variable,
            optical,
        })
    }

    pub fn font(&self) -> FontRef<'_> {
        FontRef {
            data: self.data.bytes(),
            offset: self.offset,
            key: self.key,
        }
    }

    /// The axis values for `size` (logical px) and `weight`: only the axes it has.
    pub fn variations(&self, size: f32, weight: u16) -> Vec<(&'static str, f32)> {
        let mut out = Vec::with_capacity(2);
        if self.variable {
            out.push(("wght", f32::from(weight)));
        }
        if self.optical {
            // DM Sans's axis runs from 9 to 40; a browser sets it to the size.
            out.push(("opsz", size.clamp(9.0, 40.0)));
        }
        out
    }
}

enum Slot {
    NotLoaded(&'static str, &'static str, u32),
    Loaded(FontData),
    Missing(&'static str),
}

/// Manrope, DM Sans, JetBrains Mono and the fallback fonts.
pub(crate) struct Fonts {
    manrope: FontData,
    dm_sans: FontData,
    mono: FontData,
    fallback: Vec<Slot>,
}

impl Fonts {
    /// Manrope and the system fallback list.
    pub fn system() -> Self {
        Self::with_fallback(&FALLBACK)
    }

    pub fn with_fallback(list: &[(&'static str, &'static str, u32)]) -> Self {
        let manrope = FontData::new("Manrope", Data::Static(MANROPE), 0)
            .expect("the embedded Manrope parses (checked by a test)");
        let dm_sans = FontData::new("DM Sans", Data::Static(DM_SANS), 0)
            .expect("the embedded DM Sans parses (checked by a test)");
        let mono = FontData::new("JetBrains Mono", Data::Static(JETBRAINS_MONO), 0)
            .expect("the embedded JetBrains Mono parses (checked by a test)");
        Self {
            manrope,
            dm_sans,
            mono,
            fallback: list
                .iter()
                .take(MAX_FALLBACK)
                .map(|(name, path, index)| Slot::NotLoaded(name, path, *index))
                .collect(),
        }
    }

    /// Number of fonts tried for a missing character: Manrope plus the fallback slots
    /// (DM Sans, the other primary, has its own index past them).
    pub fn count(&self) -> usize {
        1 + self.fallback.len()
    }

    /// Font `index` (0 is Manrope), reading its file the first time. None if it is not
    /// installed or does not parse.
    pub fn get(&mut self, index: usize) -> Option<&FontData> {
        if index == 0 {
            return Some(&self.manrope);
        }
        if index == DM_SANS_INDEX {
            return Some(&self.dm_sans);
        }
        if index == MONO_INDEX {
            return Some(&self.mono);
        }
        let slot = self.fallback.get_mut(index - 1)?;
        if let Slot::NotLoaded(name, path, face) = *slot {
            let elsewhere = || {
                (index == EMOJI)
                    .then(|| load(name, EMOJI_ELSEWHERE, face))
                    .flatten()
            };
            *slot = match load(name, path, face).or_else(elsewhere) {
                Some(font) => Slot::Loaded(font),
                None => Slot::Missing(name),
            };
        }
        match slot {
            Slot::Loaded(font) => Some(font),
            _ => None,
        }
    }

    /// Font `index` if it is already loaded (drawing never reads files).
    pub fn loaded(&self, index: usize) -> Option<&FontData> {
        if index == 0 {
            return Some(&self.manrope);
        }
        if index == DM_SANS_INDEX {
            return Some(&self.dm_sans);
        }
        if index == MONO_INDEX {
            return Some(&self.mono);
        }
        match self.fallback.get(index - 1)? {
            Slot::Loaded(font) => Some(font),
            _ => None,
        }
    }

    pub fn status(&self) -> Vec<(&'static str, bool)> {
        [
            ("Manrope", true),
            ("DM Sans", true),
            ("JetBrains Mono", true),
        ]
        .into_iter()
        .chain(self.fallback.iter().map(|slot| match slot {
            Slot::NotLoaded(name, ..) | Slot::Missing(name) => (*name, false),
            Slot::Loaded(font) => (font.name, true),
        }))
        .collect()
    }
}

fn load(name: &'static str, path: &str, index: u32) -> Option<FontData> {
    use std::os::unix::fs::MetadataExt;
    let file = std::fs::File::open(path).ok()?;
    let meta = file.metadata().ok()?;
    let size = meta.len();
    if size > MAX_FONT_FILE || !meta.is_file() {
        return None;
    }
    // Root's own file that no one else may write (the package's): mapped and shared.
    if meta.uid() == 0
        && meta.mode() & 0o022 == 0
        && let Some(map) = Mapping::new(&file, size as usize)
    {
        return FontData::new(name, Data::Mapped(map), index);
    }
    let mut bytes = Vec::with_capacity(size as usize);
    std::io::Read::read_to_end(&mut std::io::Read::take(&file, MAX_FONT_FILE), &mut bytes).ok()?;
    FontData::new(name, Data::Read(bytes), index)
}

#[cfg(test)]
mod mapping_tests {
    use super::{Data, FALLBACK, FontData, load};

    /// A root-owned fallback font is mapped (shared); its bytes are the file's.
    #[test]
    fn a_system_fallback_font_is_mapped_with_the_files_bytes() {
        use std::os::unix::fs::MetadataExt;
        let Some((name, path, index)) = FALLBACK.iter().copied().find(|(_, path, _)| {
            std::fs::metadata(path).is_ok_and(|m| m.uid() == 0 && m.mode() & 0o022 == 0)
        }) else {
            eprintln!("skipped: no root-owned fallback font installed at its Debian path");
            return;
        };
        let font = load(name, path, index).expect("the font loads");
        assert!(matches!(font.data, Data::Mapped(_)), "mapped");
        assert_eq!(font.data.bytes(), std::fs::read(path).unwrap().as_slice());
        assert!(font.font().charmap().map('a') != 0 || font.font().charmap().map('中') != 0);
    }

    /// A file others may write is read into memory, never mapped.
    #[test]
    fn a_font_file_others_may_write_is_read_not_mapped() {
        let path = std::env::temp_dir().join(format!("sash-text-font-{}.ttf", std::process::id()));
        std::fs::write(&path, super::MANROPE).unwrap();
        // Writable by others: never mapped, whoever owns it (the container runs as root).
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o666)).unwrap();
        let font = load("Manrope copy", path.to_str().unwrap(), 0);
        // The mapping itself (used for root's files) gives the file's bytes too.
        let file = std::fs::File::open(&path).unwrap();
        let map = super::Mapping::new(&file, super::MANROPE.len()).expect("mapped");
        drop(file);
        let mapped = FontData::new("Manrope mapped", Data::Mapped(map), 0).expect("parses");
        assert_eq!(mapped.data.bytes(), super::MANROPE);
        assert!(mapped.font().charmap().map('a') != 0);
        std::fs::remove_file(&path).unwrap();
        let font = font.expect("the copy loads");
        assert!(matches!(font.data, Data::Read(_)), "read");
        assert_eq!(font.data.bytes(), super::MANROPE);
    }
}
