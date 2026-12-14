// SPDX-License-Identifier: Apache-2.0

//! The AppStream catalogue flatpak keeps for the Flathub remote (CLAUDE.md,
//! "Software"): `<data>/flatpak/appstream/flathub/<arch>/active/appstream.xml.gz`, a
//! gzip of an AppStream collection, with cached icons in `active/icons/<W>x<H>/`.
//!
//! The file is untrusted. It is read with caps (compressed and decompressed size),
//! parsed by roxmltree with no DTD and a node cap, and at most COMPONENTS components
//! are looked at. Only desktop applications are listed (runtimes, add-ons, fonts and
//! codecs are skipped). Everything a listing shows is client text (sash-text's
//! `ClientText`): never logged or printed; `Listing` has no `Debug`. Errors carry no
//! content.
//!
//! The id an app is installed by comes from its `<bundle type="flatpak">` ref
//! (`app/<id>/<arch>/<branch>`), not from `<id>`: on Flathub 143 of 3399 apps have an
//! `<id>` that differs (an old `.desktop` suffix, measured 2026-12-14).
//!
//! Text is the English text: an element with no `xml:lang` first, else `en`, `en_US`,
//! `en-US` or `C` (the catalogue also has `en-GB` and Shavian `en-shaw`, skipped).

use std::{
    io::Read,
    path::{Path, PathBuf},
};

use sash_text::ClientText;

/// The compressed file, at most. Flathub's catalogue was 11.6 MB (2026-12-14).
pub const MAX_COMPRESSED: u64 = 32 << 20;
/// The XML after decompression, at most. Flathub's was 53.4 MB.
pub const MAX_XML: u64 = 128 << 20;
/// roxmltree's node cap (elements, text and comments). Flathub's catalogue has
/// 1.91 million nodes (parsed in about 140 ms in a release build; loading it whole
/// peaked at about 240 MB resident).
pub const MAX_NODES: u32 = 5_000_000;
/// Components looked at, at most (Flathub: 4873, of which 3399 desktop apps).
pub const MAX_COMPONENTS: usize = 16_384;
/// Paragraphs kept from a description.
pub const MAX_PARAGRAPHS: usize = 8;
/// Bytes of one paragraph kept (below sash-text's 1024-byte client text cap, so a
/// long paragraph ends in an ellipsis at a word instead of being cut mid-word).
pub const MAX_PARAGRAPH_BYTES: usize = 1000;
/// Bytes gathered from any one element's text before it is cut.
const MAX_GATHER: usize = 4096;
/// Keywords kept per app, each at most KEYWORD_BYTES.
pub const MAX_KEYWORDS: usize = 32;
/// Screenshots kept per app, and the widest thumbnail used (Flathub makes 224, 624,
/// 752 and 1248 wide).
pub const MAX_SCREENSHOTS: usize = 6;
pub const MAX_SHOT_WIDTH: u32 = 1248;
/// Only screenshots on Flathub's own server are fetched (owner, 2026-12-14: other
/// hosts skipped).
pub const SHOT_PREFIX: &str = "https://dl.flathub.org/";
const MAX_URL: usize = 2048;
const KEYWORD_BYTES: usize = 64;
/// Categories read per app.
const MAX_CATEGORY_TAGS: usize = 32;

/// The remote whose catalogue this is.
pub const REMOTE: &str = "flathub";

/// Why a catalogue could not be read. Carries nothing from the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CatalogError {
    /// No catalogue file (flatpak has not fetched it yet).
    Missing,
    /// The file could not be read.
    Unreadable,
    /// Over MAX_COMPRESSED or MAX_XML.
    TooLarge,
    /// Not a gzip stream.
    NotGzip,
    /// Not well-formed XML, not UTF-8, a DTD, or over MAX_NODES.
    BadXml,
    /// Well-formed, but not an AppStream collection (`<components>`).
    NotCatalog,
}

/// Flatpak's name for this machine's architecture.
pub fn flatpak_arch() -> &'static str {
    match std::env::consts::ARCH {
        "x86" => "i386",
        other => other,
    }
}

/// The user installation's Flathub catalogue under `data_home` (the user's
/// XDG_DATA_HOME, normally `~/.local/share`).
pub fn catalog_in(data_home: &Path) -> PathBuf {
    data_home
        .join("flatpak/appstream")
        .join(REMOTE)
        .join(flatpak_arch())
        .join("active/appstream.xml.gz")
}

/// The user installation's Flathub catalogue for `home` (`~/.local/share/...`).
pub fn user_catalog(home: &Path) -> PathBuf {
    catalog_in(&home.join(".local/share"))
}

/// Whether `id` may be an app id on a command line: `[A-Za-z0-9._-]`, 3 to 255 bytes,
/// at least three dot-separated parts, no empty part, starting with a letter (never
/// `-`, so it can never be read as an option).
pub fn valid_app_id(id: &str) -> bool {
    (3..=255).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphabetic()
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
        && id.split('.').count() >= 3
        && id.split('.').all(|part| !part.is_empty())
}

/// Whether `branch` may be a branch in a ref: `[A-Za-z0-9._-]`, 1 to 64 bytes,
/// starting with a letter or digit.
pub fn valid_branch(branch: &str) -> bool {
    (1..=64).contains(&branch.len())
        && branch.as_bytes()[0].is_ascii_alphanumeric()
        && branch
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// The sidebar's categories, from the freedesktop main and additional categories.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Category {
    Create,
    Work,
    Games,
    Develop,
    Internet,
    AudioVideo,
    Utilities,
}

impl Category {
    /// In the sidebar's order.
    pub const ALL: [Category; 7] = [
        Category::Create,
        Category::Work,
        Category::Games,
        Category::Develop,
        Category::Internet,
        Category::AudioVideo,
        Category::Utilities,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Category::Create => "Create",
            Category::Work => "Work",
            Category::Games => "Games",
            Category::Develop => "Develop",
            Category::Internet => "Internet",
            Category::AudioVideo => "Audio and video",
            Category::Utilities => "Utilities",
        }
    }

    /// The category a freedesktop category belongs to (None: not one of ours).
    pub fn from_freedesktop(name: &str) -> Option<Category> {
        Some(match name {
            "Graphics" | "2DGraphics" | "3DGraphics" | "VectorGraphics" | "RasterGraphics"
            | "Photography" | "Art" | "Scanning" => Category::Create,
            "Office" | "Education" | "Science" | "Finance" | "ProjectManagement" | "Calendar"
            | "ContactManagement" | "Database" | "Dictionary" | "Spreadsheet" | "WordProcessor"
            | "Presentation" | "Publishing" | "Math" | "Engineering" | "Electronics" => {
                Category::Work
            }
            "Game" => Category::Games,
            "Development" | "IDE" | "Debugger" | "GUIDesigner" | "RevisionControl" => {
                Category::Develop
            }
            "Network" | "Chat" | "InstantMessaging" | "WebBrowser" | "Email" | "FileTransfer"
            | "P2P" | "News" | "Feed" | "RemoteAccess" => Category::Internet,
            "AudioVideo" | "Audio" | "Video" | "Music" | "Player" | "Recorder"
            | "AudioVideoEditing" | "Midi" | "Mixer" | "TV" => Category::AudioVideo,
            "Utility" | "System" | "Settings" | "Accessibility" | "TextEditor" | "FileManager"
            | "Monitor" | "Archiving" | "Calculator" | "FileTools" | "TextTools" => {
                Category::Utilities
            }
            _ => return None,
        })
    }
}

/// One desktop application from the catalogue. Every text is client text; the struct
/// deliberately has no `Debug`.
#[derive(Clone)]
pub struct Listing {
    /// The flatpak app id (checked by [`valid_app_id`]); from the bundle's ref.
    pub id: String,
    /// The branch it is installed from (`stable` for almost every Flathub app).
    pub branch: String,
    pub name: ClientText,
    pub summary: ClientText,
    /// The description's `<p>` and `<li>` as plain paragraphs (inline markup reduced to
    /// its text), at most MAX_PARAGRAPHS.
    pub description: Vec<ClientText>,
    /// `<developer><name>`, else `<developer_name>`.
    pub developer: Option<ClientText>,
    /// `<project_license>`, as written (an SPDX expression).
    pub license: Option<ClientText>,
    /// The licence expression is made only of recognised free licences.
    pub free: bool,
    /// Ours, in [`Category::ALL`] order, without repeats.
    pub categories: Vec<Category>,
    /// A cached icon that exists as a regular file (128 px preferred, else 64 px).
    pub icon: Option<PathBuf>,
    /// The newest release's time (seconds since 1970).
    pub updated: Option<u64>,
    /// Flathub's `flathub::verification::verified` is `true`.
    pub verified: bool,
    /// The catalogue's `<id>` (what the ratings service knows the app by), if it is a
    /// plain id.
    pub component_id: Option<String>,
    /// One thumbnail link per screenshot (the widest up to MAX_SHOT_WIDTH), only on
    /// SHOT_PREFIX, at most MAX_SCREENSHOTS, the default first. Fetched only while
    /// `software.online` is on.
    pub screenshots: Vec<String>,
    /// Lowercased name, for search ranking (never shown or printed).
    name_key: String,
    /// Lowercased summary, keywords and id, for search.
    text_key: String,
}

impl Listing {
    /// The search rank of the lowercase `query` (0 best), None: no match.
    fn matches(&self, query: &str) -> Option<u8> {
        if self.name_key.starts_with(query) {
            Some(0)
        } else if self
            .name_key
            .split_whitespace()
            .any(|word| word.starts_with(query))
        {
            Some(1)
        } else if self.name_key.contains(query) {
            Some(2)
        } else if self.text_key.contains(query) {
            Some(3)
        } else {
            None
        }
    }
}

/// The desktop applications of one catalogue, sorted by name (caseless), then id.
pub struct Catalog {
    apps: Vec<Listing>,
}

impl Catalog {
    /// Reads and parses the gzip catalogue at `path`; icons are looked up in
    /// `icons/` beside it. Takes a few hundred milliseconds for Flathub: call it off the
    /// UI thread.
    pub fn load(path: &Path) -> Result<Catalog, CatalogError> {
        let file = std::fs::File::open(path).map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => CatalogError::Missing,
            _ => CatalogError::Unreadable,
        })?;
        let mut compressed = Vec::new();
        file.take(MAX_COMPRESSED + 1)
            .read_to_end(&mut compressed)
            .map_err(|_| CatalogError::Unreadable)?;
        if compressed.len() as u64 > MAX_COMPRESSED {
            return Err(CatalogError::TooLarge);
        }
        let xml = gunzip(&compressed)?;
        drop(compressed);
        let icons = path.parent().map(|p| p.join("icons"));
        Self::parse(&xml, icons.as_deref())
    }

    /// Parses an uncompressed collection; `icons` is the `icons/` directory (None:
    /// no icons).
    pub fn parse(xml: &[u8], icons: Option<&Path>) -> Result<Catalog, CatalogError> {
        if xml.len() as u64 > MAX_XML {
            return Err(CatalogError::TooLarge);
        }
        let text = std::str::from_utf8(xml).map_err(|_| CatalogError::BadXml)?;
        let options = roxmltree::ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_NODES,
            ..roxmltree::ParsingOptions::default()
        };
        // roxmltree's error is dropped: some variants carry text from the input.
        let doc = roxmltree::Document::parse_with_options(text, options)
            .map_err(|_| CatalogError::BadXml)?;
        let root = doc.root_element();
        if root.tag_name().name() != "components" {
            return Err(CatalogError::NotCatalog);
        }
        let mut apps: Vec<Listing> = Vec::new();
        // An id listed twice (Flathub has one app on both `lts` and `stable`): the
        // `stable` one wins, else the first.
        let mut seen: std::collections::HashMap<String, usize> = Default::default();
        for component in root
            .children()
            .filter(|n| n.has_tag_name("component"))
            .take(MAX_COMPONENTS)
        {
            let Some(listing) = listing(component, icons) else {
                continue;
            };
            match seen.get(&listing.id) {
                Some(&i) if apps[i].branch != "stable" && listing.branch == "stable" => {
                    apps[i] = listing;
                }
                Some(_) => {}
                None => {
                    seen.insert(listing.id.clone(), apps.len());
                    apps.push(listing);
                }
            }
        }
        apps.sort_by(|a, b| a.name.cmp_caseless(&b.name).then_with(|| a.id.cmp(&b.id)));
        Ok(Catalog { apps })
    }

    /// Every app, sorted by name.
    pub fn apps(&self) -> &[Listing] {
        &self.apps
    }

    pub fn len(&self) -> usize {
        self.apps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.apps.is_empty()
    }

    /// The app with this id.
    pub fn get(&self, id: &str) -> Option<&Listing> {
        self.apps.iter().find(|a| a.id == id)
    }

    /// Indices (into [`Catalog::apps`]) of the apps matching `query`, ignoring case:
    /// first names that start with it, then names with a word that starts with it,
    /// then names containing it, then summaries, keywords and ids containing it; by
    /// name within each rank. A blank query matches nothing.
    pub fn search(&self, query: &str) -> Vec<usize> {
        let query = query.trim().to_lowercase();
        if query.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(u8, usize)> = self
            .apps
            .iter()
            .enumerate()
            .filter_map(|(i, app)| app.matches(&query).map(|rank| (rank, i)))
            .collect();
        hits.sort();
        hits.into_iter().map(|(_, i)| i).collect()
    }

    /// Indices of the apps in `category`, by name.
    pub fn in_category(&self, category: Category) -> Vec<usize> {
        (0..self.apps.len())
            .filter(|&i| self.apps[i].categories.contains(&category))
            .collect()
    }

    /// Indices of the `n` apps with the newest releases, newest first (apps with no
    /// release time are left out).
    pub fn recently_updated(&self, n: usize) -> Vec<usize> {
        let mut dated: Vec<(u64, usize)> = self
            .apps
            .iter()
            .enumerate()
            .filter_map(|(i, a)| a.updated.map(|t| (t, i)))
            .collect();
        dated.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
        dated.into_iter().take(n).map(|(_, i)| i).collect()
    }
}

fn gunzip(compressed: &[u8]) -> Result<Vec<u8>, CatalogError> {
    if !compressed.starts_with(&[0x1f, 0x8b]) {
        return Err(CatalogError::NotGzip);
    }
    let mut xml = Vec::new();
    flate2::read::MultiGzDecoder::new(compressed)
        .take(MAX_XML + 1)
        .read_to_end(&mut xml)
        .map_err(|_| CatalogError::NotGzip)?;
    if xml.len() as u64 > MAX_XML {
        return Err(CatalogError::TooLarge);
    }
    Ok(xml)
}

type Node<'a, 'input> = roxmltree::Node<'a, 'input>;

/// Whether the element's language is English: no `xml:lang` (rank 0), or `en`,
/// `en_US`, `en-US` or `C` (rank 1). Other languages: None.
fn english(node: Node) -> Option<u8> {
    match node.attribute((roxmltree::NS_XML_URI, "lang")) {
        None => Some(0),
        Some("en" | "en_US" | "en-US" | "C") => Some(1),
        Some(_) => None,
    }
}

/// The English child element named `tag` (an untranslated one first).
fn english_child<'a, 'input>(node: Node<'a, 'input>, tag: &str) -> Option<Node<'a, 'input>> {
    let mut best: Option<(u8, Node)> = None;
    for child in node.children().filter(|c| c.has_tag_name(tag)) {
        if let Some(rank) = english(child)
            && best.is_none_or(|(b, _)| rank < b)
        {
            best = Some((rank, child));
        }
    }
    best.map(|(_, n)| n)
}

/// All text inside `node` (inline markup reduced to its text), whitespace collapsed,
/// at most MAX_GATHER bytes. Iterative: deep nesting cannot overflow the stack.
fn gather(node: Node) -> String {
    let mut out = String::new();
    let mut space = false;
    'all: for text in node.descendants().filter(|d| d.is_text()) {
        for ch in text.text().unwrap_or("").chars() {
            if ch.is_whitespace() {
                space = !out.is_empty();
                continue;
            }
            if out.len() + ch.len_utf8() + 1 > MAX_GATHER {
                break 'all;
            }
            if space {
                out.push(' ');
                space = false;
            }
            out.push(ch);
        }
    }
    out
}

fn text_of(node: Node, tag: &str) -> Option<String> {
    english_child(node, tag)
        .map(gather)
        .filter(|s| !s.is_empty())
}

/// Cuts `text` to at most `max` bytes at a word, with an ellipsis.
fn cut_at_word(text: &str, max: usize) -> String {
    if text.len() <= max {
        return text.to_owned();
    }
    let mut end = max - '…'.len_utf8();
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    let head = &text[..end];
    let head = head.rfind(' ').map_or(head, |space| &head[..space]);
    format!("{}…", head.trim_end())
}

fn description(component: Node) -> Vec<ClientText> {
    let Some(desc) = english_child(component, "description") else {
        return Vec::new();
    };
    let mut paragraphs = Vec::new();
    // `<p>` directly inside, `<li>` inside `<ul>` or `<ol>`; translated children of an
    // old-style description (with xml:lang on each `<p>`) are skipped.
    for block in desc.children().filter(|c| c.is_element()) {
        let items: Vec<Node> = match block.tag_name().name() {
            "p" => vec![block],
            "ul" | "ol" => block.children().filter(|c| c.has_tag_name("li")).collect(),
            _ => continue,
        };
        for item in items {
            if english(item).is_none() {
                continue;
            }
            let text = gather(item);
            if text.is_empty() {
                continue;
            }
            if paragraphs.len() == MAX_PARAGRAPHS {
                return paragraphs;
            }
            paragraphs.push(ClientText::new(
                cut_at_word(&text, MAX_PARAGRAPH_BYTES).as_bytes(),
            ));
        }
    }
    paragraphs
}

/// The ref's id and branch from `<bundle type="flatpak">app/<id>/<arch>/<branch>`.
fn bundle_ref(component: Node) -> Option<(String, String)> {
    let bundle = component
        .children()
        .find(|c| c.has_tag_name("bundle") && c.attribute("type") == Some("flatpak"))?;
    let text = bundle.text()?.trim();
    let mut parts = text.split('/');
    let (kind, id, _arch, branch) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    if kind != "app" || parts.next().is_some() || !valid_app_id(id) || !valid_branch(branch) {
        return None;
    }
    Some((id.to_owned(), branch.to_owned()))
}

/// The app's id and branch: the bundle's ref, else `<id>` (a trailing `.desktop`
/// dropped) on branch `stable`.
fn app_ref(component: Node) -> Option<(String, String)> {
    if component
        .children()
        .any(|c| c.has_tag_name("bundle") && c.attribute("type") == Some("flatpak"))
    {
        return bundle_ref(component);
    }
    let id = component
        .children()
        .find(|c| c.has_tag_name("id"))?
        .text()?
        .trim();
    let id = id.strip_suffix(".desktop").unwrap_or(id);
    valid_app_id(id).then(|| (id.to_owned(), "stable".to_owned()))
}

/// An icon file name: a plain name, never a path.
fn valid_icon_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 255
        && !name.contains('/')
        && !name.contains('\0')
        && !name.contains("..")
        && !name.starts_with('.')
}

fn icon(component: Node, icons: Option<&Path>) -> Option<PathBuf> {
    let icons = icons?;
    let mut candidates: Vec<(u32, &str)> = component
        .children()
        .filter(|c| c.has_tag_name("icon") && c.attribute("type") == Some("cached"))
        .filter_map(|c| {
            let size: u32 = c.attribute("height").and_then(|h| h.parse().ok())?;
            let name = c.text()?.trim();
            (matches!(size, 64 | 128) && valid_icon_name(name)).then_some((size, name))
        })
        .collect();
    candidates.sort_by_key(|c| std::cmp::Reverse(c.0));
    candidates.into_iter().find_map(|(size, name)| {
        let path = icons.join(format!("{size}x{size}")).join(name);
        std::fs::symlink_metadata(&path)
            .is_ok_and(|m| m.file_type().is_file())
            .then_some(path)
    })
}

fn categories(component: Node) -> Vec<Category> {
    let Some(list) = component.children().find(|c| c.has_tag_name("categories")) else {
        return Vec::new();
    };
    let found: Vec<Category> = list
        .children()
        .filter(|c| c.has_tag_name("category"))
        .take(MAX_CATEGORY_TAGS)
        .filter_map(|c| Category::from_freedesktop(c.text()?.trim()))
        .collect();
    Category::ALL
        .into_iter()
        .filter(|c| found.contains(c))
        .collect()
}

fn keywords(component: Node) -> Vec<String> {
    let Some(list) = english_child(component, "keywords").or_else(|| {
        // Newer catalogues put xml:lang on each keyword instead of on the list.
        component.children().find(|c| c.has_tag_name("keywords"))
    }) else {
        return Vec::new();
    };
    list.children()
        .filter(|c| c.has_tag_name("keyword") && english(*c).is_some())
        .map(gather)
        .filter(|k| !k.is_empty() && k.len() <= KEYWORD_BYTES)
        .take(MAX_KEYWORDS)
        .collect()
}

/// The newest `<release>`'s `timestamp`, or its `date` (YYYY-MM-DD...).
fn updated(component: Node) -> Option<u64> {
    let releases = component.children().find(|c| c.has_tag_name("releases"))?;
    releases
        .children()
        .filter(|c| c.has_tag_name("release"))
        .take(256)
        .filter_map(|r| {
            r.attribute("timestamp")
                .and_then(|t| t.trim().parse::<u64>().ok())
                .or_else(|| r.attribute("date").and_then(parse_date))
        })
        .max()
}

/// `YYYY-MM-DD` (anything after it ignored) as seconds since 1970, UTC midnight.
fn parse_date(date: &str) -> Option<u64> {
    let ymd = date.get(..10)?;
    let mut parts = ymd.split('-');
    let y: i64 = parts.next()?.parse().ok()?;
    let m: i64 = parts.next()?.parse().ok()?;
    let d: i64 = parts.next()?.parse().ok()?;
    if !(1970..=9999).contains(&y) || !(1..=12).contains(&m) || !(1..=31).contains(&d) {
        return None;
    }
    // Days from civil (Howard Hinnant's algorithm).
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    u64::try_from(days * 86_400).ok()
}

fn verified(component: Node) -> bool {
    component
        .children()
        .filter(|c| c.has_tag_name("custom") || c.has_tag_name("metadata"))
        .flat_map(|c| c.children())
        .any(|v| {
            v.has_tag_name("value")
                && v.attribute("key") == Some("flathub::verification::verified")
                && v.text().map(str::trim) == Some("true")
        })
}

/// Licence ids taken as free (OSI or FSF approved), exactly; a trailing `+` is
/// dropped first. Anything else, every `LicenseRef-*` included, is not recognised.
const FREE_LICENSES: &[&str] = &[
    "0BSD",
    "AFL-3.0",
    "AGPL-3.0",
    "AGPL-3.0-only",
    "AGPL-3.0-or-later",
    "Apache-1.1",
    "Apache-2.0",
    "APSL-2.0",
    "Artistic-2.0",
    "BlueOak-1.0.0",
    "BSD-2-Clause",
    "BSD-3-Clause",
    "BSD-3-Clause-Clear",
    "BSL-1.0",
    "CC-BY-3.0",
    "CC-BY-4.0",
    "CC-BY-SA-3.0",
    "CC-BY-SA-4.0",
    "CC0-1.0",
    "CDDL-1.0",
    "CECILL-2.1",
    "CECILL-B",
    "CECILL-C",
    "curl",
    "ECL-2.0",
    "EPL-1.0",
    "EPL-2.0",
    "EUPL-1.1",
    "EUPL-1.2",
    "FTL",
    "GFDL-1.2",
    "GFDL-1.2-only",
    "GFDL-1.2-or-later",
    "GFDL-1.3",
    "GFDL-1.3-only",
    "GFDL-1.3-or-later",
    "GPL-2.0",
    "GPL-2.0-only",
    "GPL-2.0-or-later",
    "GPL-3.0",
    "GPL-3.0-only",
    "GPL-3.0-or-later",
    "GPL-2",
    "GPL-3",
    "GPL-2.0-with-classpath-exception",
    "HPND",
    "IJG",
    "ISC",
    "LGPL-2.0",
    "LGPL-2.0-only",
    "LGPL-2.0-or-later",
    "LGPL-2.1",
    "LGPL-2.1-only",
    "LGPL-2.1-or-later",
    "LGPL-3.0",
    "LGPL-3.0-only",
    "LGPL-3.0-or-later",
    "LPPL-1.3c",
    "MIT",
    "MIT-0",
    "MPL-1.1",
    "MPL-2.0",
    "MS-PL",
    "MS-RL",
    "NCSA",
    "OFL-1.1",
    "OpenSSL",
    "PHP-3.0",
    "PHP-3.01",
    "PSF-2.0",
    "Python-2.0",
    "Ruby",
    "Unicode-DFS-2016",
    "Unlicense",
    "UPL-1.0",
    "Vim",
    "W3C",
    "WTFPL",
    "X11",
    "Zlib",
    "ZPL-2.0",
    "ZPL-2.1",
];

/// Whether an SPDX expression is made only of recognised free licences (operators
/// `AND`, `OR`, `WITH` in any case; parentheses; the exception after `WITH` is not
/// judged). Conservative: `MIT OR LicenseRef-proprietary` is not free.
pub fn is_free_license(expression: &str) -> bool {
    let spaced = expression.replace(['(', ')'], " ");
    let mut any = false;
    let mut after_with = false;
    for token in spaced.split_whitespace() {
        if after_with {
            after_with = false;
            continue;
        }
        match token.to_ascii_lowercase().as_str() {
            "and" | "or" => continue,
            "with" => {
                after_with = true;
                continue;
            }
            _ => {}
        }
        let id = token.strip_suffix('+').unwrap_or(token);
        if !FREE_LICENSES.contains(&id) {
            return false;
        }
        any = true;
    }
    any
}

/// An id as the ratings service keys it: letters, digits, `.`, `_`, `-`, at most 255.
pub fn plain_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 255
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

/// A screenshot link that may be fetched: on SHOT_PREFIX, short, no spaces, controls,
/// backslashes or `..`.
pub fn shot_allowed(url: &str) -> bool {
    url.len() <= MAX_URL
        && url.starts_with(SHOT_PREFIX)
        && !url.contains("..")
        && url.bytes().all(|b| b.is_ascii_graphic() && b != b'\\')
}

fn screenshots(component: Node) -> Vec<String> {
    let Some(list) = component.children().find(|c| c.has_tag_name("screenshots")) else {
        return Vec::new();
    };
    let mut shots: Vec<(bool, String)> = list
        .children()
        .filter(|c| c.has_tag_name("screenshot"))
        .take(MAX_GATHER)
        .filter_map(|shot| {
            let best = shot
                .children()
                .filter(|i| i.has_tag_name("image") && i.attribute("type") == Some("thumbnail"))
                .filter_map(|i| {
                    let width: u32 = i.attribute("width")?.parse().ok()?;
                    let url = i.text()?.trim();
                    (width <= MAX_SHOT_WIDTH && shot_allowed(url)).then_some((width, url))
                })
                .max_by_key(|(width, _)| *width)?;
            Some((shot.attribute("type") == Some("default"), best.1.to_owned()))
        })
        .take(MAX_SCREENSHOTS)
        .collect();
    // The default first; the rest keep their order.
    shots.sort_by_key(|(default, _)| !*default);
    shots.into_iter().map(|(_, url)| url).collect()
}

fn listing(component: Node, icons: Option<&Path>) -> Option<Listing> {
    if !matches!(
        component.attribute("type"),
        Some("desktop-application" | "desktop")
    ) {
        return None;
    }
    let (id, branch) = app_ref(component)?;
    let name = text_of(component, "name")?;
    let summary = text_of(component, "summary").unwrap_or_default();
    let developer = english_child(component, "developer")
        .and_then(|d| text_of(d, "name"))
        .or_else(|| text_of(component, "developer_name"));
    let license = component
        .children()
        .find(|c| c.has_tag_name("project_license"))
        .map(gather)
        .filter(|l| !l.is_empty());
    let keywords = keywords(component);
    let mut text_key = summary.to_lowercase();
    for keyword in &keywords {
        text_key.push('\n');
        text_key.push_str(&keyword.to_lowercase());
    }
    text_key.push('\n');
    text_key.push_str(&id.to_lowercase());
    Some(Listing {
        branch,
        name: ClientText::new(name.as_bytes()),
        summary: ClientText::new(summary.as_bytes()),
        description: description(component),
        developer: developer.map(|d| ClientText::new(d.as_bytes())),
        free: license.as_deref().is_some_and(is_free_license),
        license: license.map(|l| ClientText::new(l.as_bytes())),
        categories: categories(component),
        icon: icon(component, icons),
        updated: updated(component),
        verified: verified(component),
        component_id: text_of(component, "id").filter(|i| plain_id(i)),
        screenshots: screenshots(component),
        name_key: name.to_lowercase(),
        text_key,
        id,
    })
}

#[cfg(test)]
mod tests;
