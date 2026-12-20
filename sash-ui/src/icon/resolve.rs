// SPDX-License-Identifier: Apache-2.0

//! One way to find an app's icon, used everywhere an app is shown (owner, 2026-12-20,
//! "Icons everywhere"): the dock, the launcher, the switchers, desktop shortcuts, quick
//! settings and Settings, notifications, the lock screen, System monitor.
//!
//! An app is found by [`Apps::for_app_id`], [`Apps::for_stream`] or by index; its icon
//! is Sash's own for Sash's apps, else a chain of candidates tried in order at each
//! size until one is found and drawn:
//! 1. the entry's `Icon=`: a checked absolute path ([`IconLoader::entry_path`]) and
//!    then its file name as a name, or a name;
//! 2. that name's symbolic version (`<name>-symbolic`, drawn tinted);
//! 3. the name with its last `-part` taken off, again and again;
//! 4. a generic icon for its main category (`Categories=`);
//! 5. the theme's `application-x-executable`;
//! 6. Sash's own app glyph ([`IconLoader::fallback`]).
//!
//! A window that belongs to no installed app tries its app id (and the app id in
//! lowercase) as names first. Names stay untrusted: each is an [`IconName`], never a
//! path, and nothing here logs.

use std::{cell::RefCell, rc::Rc};

use super::{AppIcon, IconLoader, IconName, IconPath, IconRaster, IconSource};
use crate::apps::{Apps, StreamIdentity};
use crate::desktop::DesktopEntry;

/// The theme's generic program icon, before Sash's own glyph.
pub const GENERIC_APP: &str = "application-x-executable";
/// Names a dash-stripping walk tries at most.
const MAX_STRIPPED: usize = 8;
/// Candidates kept per chain.
const MAX_CANDIDATES: usize = 24;

/// One icon to try.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Candidate {
    Name(IconName),
    Path(IconPath),
}

/// The generic icon of a freedesktop main category (the first one listed that has
/// one).
pub fn category_icon(categories: &[String]) -> Option<&'static str> {
    categories.iter().find_map(|c| {
        Some(match c.as_str() {
            "AudioVideo" | "Audio" | "Video" => "applications-multimedia",
            "Development" => "applications-development",
            "Education" | "Science" => "applications-science",
            "Game" => "applications-games",
            "Graphics" => "applications-graphics",
            "Network" => "applications-internet",
            "Office" => "applications-office",
            "Settings" => "preferences-desktop",
            "System" => "applications-system",
            "Utility" => "applications-utilities",
            _ => return None,
        })
    })
}

/// A chain of candidates, built in order (no repeats, capped).
#[derive(Default, Clone, Debug, PartialEq, Eq)]
pub struct Chain {
    candidates: Vec<Candidate>,
}

impl Chain {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn candidates(&self) -> &[Candidate] {
        &self.candidates
    }

    fn push(&mut self, c: Candidate) {
        if self.candidates.len() < MAX_CANDIDATES && !self.candidates.contains(&c) {
            self.candidates.push(c);
        }
    }

    /// An already checked name, with the variants of [`Chain::name`].
    pub fn push_name(&mut self, name: &IconName) -> &mut Self {
        let text = name.as_str().to_owned();
        self.name(&text)
    }

    /// `other`'s candidates after these.
    pub fn extend(&mut self, other: Chain) -> &mut Self {
        for c in other.candidates {
            self.push(c);
        }
        self
    }

    /// `name` alone (no variants); ignored when it is not a valid name.
    pub fn exact(&mut self, name: &str) -> &mut Self {
        if let Ok(n) = IconName::parse(name.as_bytes()) {
            self.push(Candidate::Name(n));
        }
        self
    }

    /// `name`, its symbolic version, then the name less its last `-part`, again and
    /// again (rules 1 to 3).
    pub fn name(&mut self, name: &str) -> &mut Self {
        let Ok(parsed) = IconName::parse(name.as_bytes()) else {
            return self;
        };
        let base = parsed.as_str().to_owned();
        self.push(Candidate::Name(parsed.clone()));
        if !parsed.is_symbolic() {
            self.exact(&format!("{base}-symbolic"));
        }
        let mut rest = base.as_str();
        for _ in 0..MAX_STRIPPED {
            let Some((head, _)) = rest.rsplit_once('-') else {
                break;
            };
            if head.is_empty() {
                break;
            }
            self.exact(head);
            rest = head;
        }
        self
    }

    /// An entry's `Icon=` (a checked absolute path and its file name, or a name) and
    /// its category's generic icon.
    pub fn entry(&mut self, loader: &IconLoader, entry: &DesktopEntry) -> &mut Self {
        if let Some(icon) = entry.icon.as_deref() {
            self.icon_value(loader, icon);
        }
        if let Some(generic) = category_icon(&entry.categories) {
            self.exact(generic);
        }
        self
    }

    /// An `Icon=` value: an absolute path (checked) and then its file name as a name,
    /// or a name.
    pub fn icon_value(&mut self, loader: &IconLoader, icon: &str) -> &mut Self {
        if icon.starts_with('/') {
            if let Some(path) = loader.entry_path(icon.as_bytes()) {
                self.push(Candidate::Path(path));
            }
            let file = icon.rsplit('/').next().unwrap_or("");
            let stem = file.rsplit_once('.').map_or(file, |(s, _)| s);
            self.name(stem);
        } else {
            self.name(icon);
        }
        self
    }

    /// The generic program icon (rule 5).
    pub fn generic(&mut self) -> &mut Self {
        self.exact(GENERIC_APP)
    }

    /// The icon source: the first candidate that draws, else Sash's own glyph.
    pub fn source(&self, loader: &Rc<RefCell<IconLoader>>) -> Rc<dyn IconSource> {
        Rc::new(ChainIcon {
            loader: loader.clone(),
            candidates: self.candidates.clone(),
        })
    }
}

/// An icon made of candidates, tried in order at each size.
pub struct ChainIcon {
    loader: Rc<RefCell<IconLoader>>,
    candidates: Vec<Candidate>,
}

impl ChainIcon {
    /// The first candidate that draws at `px` (tests).
    pub fn chosen(&self, px: u32, scale: f32) -> Option<usize> {
        let mut loader = self.loader.borrow_mut();
        self.candidates
            .iter()
            .position(|c| try_one(&mut loader, c, px, scale).is_some())
    }

    /// The candidate `icon` draws at `px`, when it is a chain (tests; None: Sash's own
    /// glyph, or not a chain).
    pub fn chosen_of(icon: &Rc<dyn IconSource>, px: u32) -> Option<usize> {
        icon.as_chain()?.chosen(px, 1.0)
    }
}

fn try_one(loader: &mut IconLoader, c: &Candidate, px: u32, scale: f32) -> Option<Rc<IconRaster>> {
    match c {
        Candidate::Name(n) => loader.try_named(n, px, scale),
        Candidate::Path(p) => loader.try_path(p, px),
    }
}

impl IconSource for ChainIcon {
    fn raster(&self, px: u32, scale: f32) -> Option<Rc<IconRaster>> {
        let mut loader = self.loader.borrow_mut();
        for c in &self.candidates {
            if let Some(raster) = try_one(&mut loader, c, px, scale) {
                return Some(raster);
            }
        }
        Some(loader.fallback(px.clamp(1, super::MAX_ICON_PX)))
    }

    fn as_chain(&self) -> Option<&ChainIcon> {
        Some(self)
    }
}

/// The candidates of `apps.entries[index]`, with the generic tail.
pub fn entry_chain(loader: &IconLoader, apps: &Apps, index: usize) -> Chain {
    let mut chain = Chain::new();
    if let Some(entry) = apps.entries.get(index) {
        chain.entry(loader, entry);
    }
    chain.generic();
    chain
}

/// The icon of `apps.entries[index]`: Sash's own for Sash's apps, else its chain.
pub fn app_icon(loader: &Rc<RefCell<IconLoader>>, apps: &Apps, index: usize) -> Rc<dyn IconSource> {
    if let Some(own) = AppIcon::of(apps, index) {
        return own.source();
    }
    let chain = entry_chain(&loader.borrow(), apps, index);
    chain.source(loader)
}

/// The icon of a desktop entry that is not in the app list (an autostart file), with
/// the generic tail.
pub fn entry_icon(loader: &Rc<RefCell<IconLoader>>, entry: &DesktopEntry) -> Rc<dyn IconSource> {
    let mut chain = Chain::new();
    chain.entry(&loader.borrow(), entry).generic();
    chain.source(loader)
}

/// The icon of a window by its app id: its app's, else the app id (as given, then in
/// lowercase) as names, then the generic tail.
pub fn window_icon(
    loader: &Rc<RefCell<IconLoader>>,
    apps: &Apps,
    app_id: &str,
) -> Rc<dyn IconSource> {
    if let Some(index) = apps.for_app_id(app_id) {
        return app_icon(loader, apps, index);
    }
    let mut chain = Chain::new();
    chain
        .name(app_id)
        .name(&app_id.to_ascii_lowercase())
        .generic();
    chain.source(loader)
}

/// The icon of an app playing sound: its app's ([`Apps::for_stream`]), else the icon
/// name and ids its stream gives, then the generic tail.
pub fn stream_icon(
    loader: &Rc<RefCell<IconLoader>>,
    apps: &Apps,
    stream: &StreamIdentity,
    name: &sash_text::ClientText,
) -> Rc<dyn IconSource> {
    if let Some(index) = apps.for_stream(stream, name) {
        return app_icon(loader, apps, index);
    }
    let mut chain = Chain::new();
    for id in [&stream.icon_name, &stream.portal_app_id, &stream.app_id]
        .into_iter()
        .flatten()
    {
        chain.name(id);
    }
    chain.generic();
    chain.source(loader)
}

/// An icon by name (or checked absolute path) from app data with no app behind it (a
/// menu action's `Icon=`), with the generic tail.
pub fn named_icon(loader: &Rc<RefCell<IconLoader>>, icon: &str) -> Rc<dyn IconSource> {
    let mut chain = Chain::new();
    chain.icon_value(&loader.borrow(), icon).generic();
    chain.source(loader)
}
