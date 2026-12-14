// SPDX-License-Identifier: Apache-2.0

//! The fonts: Manrope, embedded, and a fixed list of fallback fonts read from
//! /usr/share/fonts (Debian 13 package paths) when first needed. Fallback fonts are
//! never bundled or downloaded.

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
    Owned(Vec<u8>),
}

impl FontData {
    fn new(name: &'static str, data: Data, index: u32) -> Option<Self> {
        let bytes = match &data {
            Data::Static(b) => *b,
            Data::Owned(b) => b.as_slice(),
        };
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
        let data = match &self.data {
            Data::Static(b) => *b,
            Data::Owned(b) => b.as_slice(),
        };
        FontRef {
            data,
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
            *slot = match load(name, path, face) {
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
    let size = std::fs::metadata(path).ok()?.len();
    if size > MAX_FONT_FILE {
        return None;
    }
    let bytes = std::fs::read(path).ok()?;
    FontData::new(name, Data::Owned(bytes), index)
}
