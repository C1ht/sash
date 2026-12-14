// SPDX-License-Identifier: Apache-2.0

//! Loading icons: first-party symbols, theme icons by name, checked absolute paths.
//! Every result is cached by source and size; every failure (no file, a file too
//! large, hostile or over its work budget) gives the fallback icon and is remembered,
//! so it is not tried again in the session.
//!
//! The system loader reads /usr/share/icons and /usr/share/pixmaps (owner, M17 E3),
//! starting from Adwaita, and Flatpak's exported icons (owner, 2026-12-14, CLAUDE.md
//! "Software"): the system installation's (root's files) and the user's own (the
//! user's files). A file is read only if, with links resolved, it lies inside one of
//! those folders and belongs to whom that folder requires.

use std::{
    cell::RefCell,
    collections::HashSet,
    path::{Path, PathBuf},
    rc::Rc,
    time::Duration,
};

use resvg::tiny_skia::Pixmap;

use super::{
    IconRaster, IconSource,
    cache::IconCache,
    lookup::{Themes, read_capped},
    name::{IconName, IconPath},
    png::{self, MAX_PNG_BYTES},
    svg::{self, GUARD, MAX_SVG_BYTES},
    symbols::Symbol,
};

/// Rasterised icons kept (all sizes together).
pub const CACHE_BYTES: usize = 8 * 1024 * 1024;
pub const SYSTEM_ICONS: &str = "/usr/share/icons";
pub const SYSTEM_PIXMAPS: &str = "/usr/share/pixmaps";
pub const SYSTEM_THEME: &str = "Adwaita";

#[derive(Clone, PartialEq, Eq, Hash)]
enum Source {
    Symbol(Symbol),
    Name(IconName, u32),
    Path(IconPath),
    /// An app's own folder ([`IconLoader::app_file`]): kept apart from `Path`, whose
    /// theme-root check may refuse the same file.
    AppFile(IconPath),
}

/// Counters, for tests and measurements.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    pub rasterised: u64,
    pub failed: u64,
    pub fallbacks: u64,
}

/// Whose files a trusted folder's icons must be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Owner {
    /// Tests' made-up folders.
    Anyone,
    Root,
    /// The user running the app (the user's own Flatpak installation).
    Me,
}

pub struct IconLoader {
    themes: Themes,
    theme: String,
    /// The folders a file may lie in once links are resolved, and whose it must be.
    trusted: Vec<(PathBuf, Owner)>,
    /// This process's user id (for `Owner::Me`).
    me: u32,
    budget: Duration,
    cache: IconCache<(Source, u32)>,
    failed: HashSet<(Source, u32)>,
    stats: Stats,
}

impl IconLoader {
    /// /usr/share/icons and /usr/share/pixmaps, then Flatpak's exported icons (the
    /// system's, then the user's under the session's data home), Adwaita first.
    pub fn system() -> Self {
        let var = |k: &str| std::env::var(k).ok();
        Self::system_with(
            crate::desktop::data_home(var("XDG_DATA_HOME").as_deref(), var("HOME").as_deref())
                .as_deref(),
        )
    }

    /// The system loader with the user's Flatpak installation under `data_home`
    /// (None: the system's folders only).
    pub fn system_with(data_home: Option<&Path>) -> Self {
        let flatpak_system = PathBuf::from(crate::desktop::FLATPAK_SYSTEM);
        let flatpak_user = data_home.map(crate::desktop::flatpak_user);
        let mut icons = vec![
            PathBuf::from(SYSTEM_ICONS),
            flatpak_system.join("exports/share/icons"),
        ];
        let mut trusted = vec![
            (PathBuf::from(SYSTEM_ICONS), Owner::Root),
            (PathBuf::from(SYSTEM_PIXMAPS), Owner::Root),
            // Exported icons are links into the installation's app folders.
            (flatpak_system, Owner::Root),
        ];
        if let Some(user) = flatpak_user {
            icons.push(user.join("exports/share/icons"));
            trusted.push((user, Owner::Me));
        }
        Self::with_trusted(
            icons,
            vec![PathBuf::from(SYSTEM_PIXMAPS)],
            SYSTEM_THEME,
            trusted,
        )
    }

    /// Other roots (tests); `require_root` refuses files not owned by root.
    pub fn new(
        icons: Vec<PathBuf>,
        pixmaps: Vec<PathBuf>,
        theme: &str,
        require_root: bool,
    ) -> Self {
        let owner = if require_root {
            Owner::Root
        } else {
            Owner::Anyone
        };
        let trusted = icons
            .iter()
            .chain(&pixmaps)
            .map(|r| (r.clone(), owner))
            .collect();
        Self::with_trusted(icons, pixmaps, theme, trusted)
    }

    /// Icon and pixmap roots, and the folders files may lie in with their owners.
    pub fn with_trusted(
        icons: Vec<PathBuf>,
        pixmaps: Vec<PathBuf>,
        theme: &str,
        trusted: Vec<(PathBuf, Owner)>,
    ) -> Self {
        use std::os::unix::fs::MetadataExt;
        let me = std::fs::metadata("/proc/self").map_or(u32::MAX, |m| m.uid());
        Self {
            themes: Themes::new(icons, pixmaps),
            theme: theme.to_string(),
            trusted,
            me,
            budget: GUARD,
            cache: IconCache::new(CACHE_BYTES),
            failed: HashSet::new(),
            stats: Stats::default(),
        }
    }

    /// Looks names up in theme `name` from now on (empty: the system's, Adwaita);
    /// icons already drawn are drawn again from the new theme. A name that is not a
    /// theme's directory name is refused.
    pub fn set_theme(&mut self, name: &str) -> bool {
        let name = if name.is_empty() { SYSTEM_THEME } else { name };
        if !super::index::is_theme_name(name) {
            return false;
        }
        if name != self.theme {
            self.theme = name.to_string();
            self.cache.clear();
            self.failed.clear();
        }
        true
    }

    pub fn theme(&self) -> &str {
        &self.theme
    }

    /// The installed icon themes (for the Settings picker).
    pub fn installed_themes(&self) -> Vec<String> {
        self.themes.installed()
    }

    /// The wall-clock guard for parsing and for drawing one SVG (tests lower it); the
    /// work budget is in `svg`.
    pub fn set_budget(&mut self, budget: Duration) {
        self.budget = budget;
    }

    pub fn stats(&self) -> Stats {
        self.stats
    }

    pub fn cache_bytes(&self) -> usize {
        self.cache.bytes()
    }

    pub fn cached(&self) -> usize {
        self.cache.len()
    }

    /// The roots files may be read from.
    pub fn roots(&self) -> Vec<PathBuf> {
        self.themes.roots().cloned().collect()
    }

    /// A first-party chrome icon (a mask).
    pub fn symbol(&mut self, symbol: Symbol, px: u32) -> Rc<IconRaster> {
        self.get(Source::Symbol(symbol), px, |loader, px| {
            loader.svg(symbol.svg(), px).map(mask)
        })
    }

    /// A theme icon by name, at `px` device pixels on an output at `scale`.
    pub fn named(&mut self, name: &IconName, px: u32, scale: f32) -> Rc<IconRaster> {
        let scale = if scale.is_finite() && scale >= 1.0 {
            (scale.ceil() as u32).min(16)
        } else {
            1
        };
        let symbolic = name.is_symbolic();
        let name_for = name.clone();
        self.get(Source::Name(name.clone(), scale), px, move |loader, px| {
            let size = (px / scale).max(1);
            let theme = loader.theme.clone();
            let file = loader.themes.find(&name_for, size, scale, &theme)?;
            loader.file(&file, px, symbolic)
        })
    }

    /// Whether the theme (or its parents, hicolor, pixmaps) has `name` for `px` device
    /// pixels at `scale`: a lookup only, nothing is read or drawn (Files picks the
    /// first of a type's icon names that exists).
    pub fn has_named(&mut self, name: &IconName, px: u32, scale: f32) -> bool {
        let scale = if scale.is_finite() && scale >= 1.0 {
            (scale.ceil() as u32).min(16)
        } else {
            1
        };
        let size = (px.clamp(1, super::MAX_ICON_PX) / scale).max(1);
        let theme = self.theme.clone();
        self.themes.find(name, size, scale, &theme).is_some()
    }

    /// An icon from a checked absolute path (Desktop Entry `Icon=/...`).
    pub fn path(&mut self, path: &IconPath, px: u32) -> Rc<IconRaster> {
        let file = path.path().to_path_buf();
        self.get(Source::Path(path.clone()), px, move |loader, px| {
            loader.file(&file, px, false)
        })
    }

    /// An app's own icon from a folder the app chose (Software: the icons of the
    /// user's Flatpak catalogue, owner 2026-12-14, CLAUDE.md "Software"): `path` was
    /// confined to that folder by [`IconPath::check`] (links resolved, no ".."), so it
    /// is neither looked up in the theme roots nor required to be root's; the same
    /// size caps, budget and cache apply.
    pub fn app_file(&mut self, path: &IconPath, px: u32) -> Rc<IconRaster> {
        let file = path.path().to_path_buf();
        self.get(Source::AppFile(path.clone()), px, move |loader, px| {
            loader.raster_of(&file.canonicalize().ok()?, px, false)
        })
    }

    /// The icon shown when an icon cannot be found or drawn.
    pub fn fallback(&mut self, px: u32) -> Rc<IconRaster> {
        self.stats.fallbacks += 1;
        self.symbol(Symbol::App, px)
    }

    fn get(
        &mut self,
        source: Source,
        px: u32,
        load: impl FnOnce(&mut Self, u32) -> Option<IconRaster>,
    ) -> Rc<IconRaster> {
        let px = px.clamp(1, super::MAX_ICON_PX);
        let key = (source, px);
        if let Some(hit) = self.cache.get(&key) {
            return hit;
        }
        let is_fallback = key.0 == Source::Symbol(Symbol::App);
        if self.failed.contains(&key) {
            return if is_fallback {
                Rc::new(IconRaster::Mask(vec![0; (px * px) as usize]))
            } else {
                self.fallback(px)
            };
        }
        match load(self, px) {
            Some(raster) => {
                self.stats.rasterised += 1;
                let raster = Rc::new(raster);
                self.cache.insert(key, raster.clone());
                raster
            }
            None => {
                self.stats.failed += 1;
                self.failed.insert(key);
                if is_fallback {
                    Rc::new(IconRaster::Mask(vec![0; (px * px) as usize]))
                } else {
                    self.fallback(px)
                }
            }
        }
    }

    fn file(&self, file: &Path, px: u32, symbolic: bool) -> Option<IconRaster> {
        use std::os::unix::fs::MetadataExt;
        // With links resolved, the file must still be inside a trusted folder, and
        // belong to whom that folder requires.
        let real = file.canonicalize().ok()?;
        let uid = std::fs::metadata(&real).ok()?.uid();
        let allowed = self.trusted.iter().any(|(dir, owner)| {
            dir.canonicalize().is_ok_and(|d| real.starts_with(d))
                && match owner {
                    Owner::Anyone => true,
                    Owner::Root => uid == 0,
                    Owner::Me => uid == self.me,
                }
        });
        if !allowed {
            return None;
        }
        self.raster_of(&real, px, symbolic)
    }

    /// Draws a resolved .svg or .png file at `px` (the caps apply).
    fn raster_of(&self, real: &Path, px: u32, symbolic: bool) -> Option<IconRaster> {
        if !std::fs::metadata(real).is_ok_and(|m| m.is_file()) {
            return None;
        }
        let pixmap = match real.extension().and_then(|e| e.to_str()) {
            Some("svg") => self.svg(&read_capped(real, MAX_SVG_BYTES)?, px)?,
            Some("png") => png::render(&read_capped(real, MAX_PNG_BYTES)?, px).ok()?,
            _ => return None,
        };
        Some(if symbolic {
            mask(pixmap)
        } else {
            IconRaster::Color(pixmap.take())
        })
    }

    fn svg(&self, bytes: &[u8], px: u32) -> Option<Pixmap> {
        svg::render(bytes, px, self.budget).ok()
    }
}

/// The alpha channel only: a symbolic icon, tinted when drawn.
fn mask(pixmap: Pixmap) -> IconRaster {
    IconRaster::Mask(
        pixmap
            .data()
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| p[3])
            .collect(),
    )
}

/// A first-party icon for a widget.
pub struct SymbolIcon {
    loader: Rc<RefCell<IconLoader>>,
    symbol: Symbol,
}

impl SymbolIcon {
    pub fn new(loader: Rc<RefCell<IconLoader>>, symbol: Symbol) -> Rc<Self> {
        Rc::new(Self { loader, symbol })
    }
}

impl IconSource for SymbolIcon {
    fn raster(&self, px: u32, _scale: f32) -> Option<Rc<IconRaster>> {
        Some(self.loader.borrow_mut().symbol(self.symbol, px))
    }
}

/// A theme icon by (untrusted) name for a widget.
pub struct ThemedIcon {
    loader: Rc<RefCell<IconLoader>>,
    name: IconName,
}

impl ThemedIcon {
    pub fn new(loader: Rc<RefCell<IconLoader>>, name: IconName) -> Rc<Self> {
        Rc::new(Self { loader, name })
    }
}

impl IconSource for ThemedIcon {
    fn raster(&self, px: u32, scale: f32) -> Option<Rc<IconRaster>> {
        Some(self.loader.borrow_mut().named(&self.name, px, scale))
    }
}
