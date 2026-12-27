// SPDX-License-Identifier: Apache-2.0

//! Loading icons: first-party symbols, theme icons by name, checked absolute paths.
//! Every result is cached by source and size; every failure (no file, a file too
//! large, hostile or over its work budget) gives the fallback icon and is remembered,
//! so it is not tried again until [`IconLoader::refresh`] (the app list read again) or
//! a theme change.
//!
//! The system loader reads /usr/share/icons and /usr/share/pixmaps (owner, M17 E3),
//! starting from Adwaita, Flatpak's exported icons (owner, 2026-12-14, CLAUDE.md
//! "Software"): the system installation's (root's files) and the user's own (the
//! user's files), and the user's own icon folders and root-owned data directories
//! (owner, 2026-12-20, "Icons everywhere"). A file is read only if, with links
//! resolved, it lies inside one of those folders and belongs to whom that folder
//! requires.

use std::{
    cell::RefCell,
    collections::{HashMap, HashSet},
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
/// Names looked for whose answer is kept (`IconLoader::has_named`).
const HAS_KEPT: usize = 4096;
pub const SYSTEM_ICONS: &str = "/usr/share/icons";
pub const SYSTEM_PIXMAPS: &str = "/usr/share/pixmaps";
/// The system data directory (root's).
pub const SYSTEM_DATA: &str = "/usr/share";
pub const SYSTEM_THEME: &str = "Adwaita";

#[derive(Clone, PartialEq, Eq, Hash)]
enum Source {
    /// A glyph and its line, in hundredths on the 24 grid.
    Symbol(Symbol, u16),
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
    /// Whether a name was there (`has_named`): each looks through every theme's folders,
    /// and Files asks for every item it shows.
    has: HashMap<(IconName, u32, u32), bool>,
    stats: Stats,
}

impl IconLoader {
    /// The session's loader: the user's own icon folders (`~/.icons` and
    /// `$XDG_DATA_HOME/icons`, the user's files), /usr/share/icons, the other root-owned
    /// `$XDG_DATA_DIRS/*/icons`, Flatpak's exported icons (the system's, then the
    /// user's), and /usr/share/pixmaps; Adwaita first.
    pub fn system() -> Self {
        let var = |k: &str| std::env::var(k).ok();
        let home = var("HOME").filter(|h| h.starts_with('/'));
        let data_home = crate::desktop::data_home(var("XDG_DATA_HOME").as_deref(), home.as_deref());
        // No home given: only the $XDG_DATA_DIRS part.
        let data_dirs = crate::desktop::data_dirs(None, None, var("XDG_DATA_DIRS").as_deref());
        Self::session_with(
            home.as_deref().map(Path::new),
            data_home.as_deref(),
            &data_dirs,
        )
    }

    /// The system loader with the user's Flatpak installation and icon folders under
    /// `data_home` (None: the system's folders only), the default data directories.
    pub fn system_with(data_home: Option<&Path>) -> Self {
        let dirs = [
            PathBuf::from("/usr/local/share"),
            PathBuf::from("/usr/share"),
        ];
        Self::session_with(None, data_home, &dirs)
    }

    /// The loader for a session with `home`, `data_home` and the system data
    /// directories `data_dirs` (`$XDG_DATA_DIRS`, in order). Owner, 2026-12-20 ("Icons
    /// everywhere"): the user's own icon folders are read as the user's files; a data
    /// directory's `icons` is read only when both are root's; Flatpak's exports as
    /// before. An absolute `Icon=` path ([`IconLoader::entry_path`]) may lie in a
    /// root-owned icon root or system data directory, or in the user's data home.
    pub fn session_with(
        home: Option<&Path>,
        data_home: Option<&Path>,
        data_dirs: &[PathBuf],
    ) -> Self {
        use std::os::unix::fs::MetadataExt;
        let flatpak_system = PathBuf::from(crate::desktop::FLATPAK_SYSTEM);
        let flatpak_user = data_home.map(crate::desktop::flatpak_user);
        let exports = |install: &Path| install.join("exports/share");
        let root_owned = |p: &Path| std::fs::metadata(p).is_ok_and(|m| m.uid() == 0);
        let mut icons: Vec<PathBuf> = Vec::new();
        let mut trusted: Vec<(PathBuf, Owner)> = Vec::new();
        let add = |list: &mut Vec<PathBuf>, p: PathBuf| {
            if !list.contains(&p) {
                list.push(p);
            }
        };
        // The user's own folders first (the spec's order: $HOME/.icons, then the data
        // directories, the data home first).
        if let Some(home) = home {
            add(&mut icons, home.join(".icons"));
            trusted.push((home.join(".icons"), Owner::Me));
        }
        if let Some(dh) = data_home {
            add(&mut icons, dh.join("icons"));
            // The data home holds the user's icons, its Flatpak installation and the
            // folders absolute Icon= paths of the user's own entries point into.
            trusted.push((dh.to_path_buf(), Owner::Me));
        }
        add(&mut icons, PathBuf::from(SYSTEM_ICONS));
        trusted.push((PathBuf::from(SYSTEM_DATA), Owner::Root));
        for dir in data_dirs {
            let is_export = *dir == exports(&flatpak_system)
                || flatpak_user.as_deref().is_some_and(|u| *dir == exports(u));
            if is_export || !dir.is_absolute() || data_home.is_some_and(|d| d == dir) {
                continue;
            }
            if dir.as_path() != Path::new(SYSTEM_DATA)
                && root_owned(dir)
                && root_owned(&dir.join("icons"))
            {
                add(&mut icons, dir.join("icons"));
            }
            if root_owned(dir) && !trusted.iter().any(|(d, _)| d == dir) {
                trusted.push((dir.clone(), Owner::Root));
            }
        }
        add(&mut icons, exports(&flatpak_system).join("icons"));
        // Exported icons are links into the installation's app folders.
        trusted.push((flatpak_system, Owner::Root));
        if let Some(user) = flatpak_user {
            add(&mut icons, exports(&user).join("icons"));
            trusted.push((user, Owner::Me));
        }
        trusted.push((PathBuf::from(SYSTEM_PIXMAPS), Owner::Root));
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
            has: HashMap::new(),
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
            self.has.clear();
            self.themes.forget();
        }
        true
    }

    /// Reads the icon folders again from the next lookup on (owner, 2026-12-20): the
    /// listings and index.theme files read so far and the icons that were not found
    /// are forgotten; icons already drawn are kept. Called when the app list was read
    /// again (an app was installed or removed).
    pub fn refresh(&mut self) {
        self.themes.forget();
        self.failed.clear();
        self.has.clear();
    }

    /// How many directory listings are kept (tests).
    pub fn listings(&self) -> usize {
        self.themes.listings()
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
        self.symbol_lined(symbol, super::symbols::LINE, px)
    }

    /// The same with another line than the usual one.
    fn symbol_lined(&mut self, symbol: Symbol, line: u16, px: u32) -> Rc<IconRaster> {
        self.get(Source::Symbol(symbol, line), px, |loader, px| {
            loader.svg(&symbol.lined(line), px).map(mask)
        })
    }

    /// A theme icon by name, at `px` device pixels on an output at `scale`.
    pub fn named(&mut self, name: &IconName, px: u32, scale: f32) -> Rc<IconRaster> {
        match self.try_named(name, px, scale) {
            Some(raster) => raster,
            None => self.fallback(px.clamp(1, super::MAX_ICON_PX)),
        }
    }

    /// A theme icon by name, or None when it cannot be found or drawn (the fallback
    /// chain of [`super::resolve`] tries the next name).
    pub fn try_named(&mut self, name: &IconName, px: u32, scale: f32) -> Option<Rc<IconRaster>> {
        let scale = if scale.is_finite() && scale >= 1.0 {
            (scale.ceil() as u32).min(16)
        } else {
            1
        };
        let symbolic = name.is_symbolic();
        let name_for = name.clone();
        self.lookup(Source::Name(name.clone(), scale), px, move |loader, px| {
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
        let key = (name.clone(), size, scale);
        if let Some(&has) = self.has.get(&key) {
            return has;
        }
        let theme = self.theme.clone();
        let has = self.themes.find(name, size, scale, &theme).is_some();
        if self.has.len() >= HAS_KEPT {
            self.has.clear();
        }
        self.has.insert(key, has);
        has
    }

    /// An icon from a checked absolute path (Desktop Entry `Icon=/...`).
    pub fn path(&mut self, path: &IconPath, px: u32) -> Rc<IconRaster> {
        match self.try_path(path, px) {
            Some(raster) => raster,
            None => self.fallback(px.clamp(1, super::MAX_ICON_PX)),
        }
    }

    /// An icon from a checked absolute path, or None when it cannot be drawn.
    pub fn try_path(&mut self, path: &IconPath, px: u32) -> Option<Rc<IconRaster>> {
        let file = path.path().to_path_buf();
        self.lookup(Source::Path(path.clone()), px, move |loader, px| {
            loader.file(&file, px, false)
        })
    }

    /// Checks a Desktop Entry's absolute `Icon=` path (owner, 2026-12-20, "Icons
    /// everywhere"): a .png or .svg (never .xpm) with no ".." that, with every link
    /// resolved, is a regular file inside one of the loader's trusted folders (a
    /// root-owned icon root or system data directory, or the user's data home),
    /// belongs to whom that folder requires, and lies on the same filesystem as that
    /// folder (never on another mount). None otherwise.
    pub fn entry_path(&self, bytes: &[u8]) -> Option<IconPath> {
        use std::os::unix::fs::MetadataExt;
        let text = std::str::from_utf8(bytes).ok()?;
        let path = Path::new(text);
        if !path.is_absolute() || text.contains('\0') {
            return None;
        }
        if path
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return None;
        }
        let ext_ok =
            |p: &Path| matches!(p.extension().and_then(|e| e.to_str()), Some("png" | "svg"));
        if !ext_ok(path) {
            return None;
        }
        let real = path.canonicalize().ok()?;
        if !ext_ok(&real) {
            return None;
        }
        let meta = std::fs::metadata(&real).ok()?;
        if !meta.is_file() {
            return None;
        }
        let inside = self.trusted.iter().any(|(dir, owner)| {
            let Ok(dir) = dir.canonicalize() else {
                return false;
            };
            real.starts_with(&dir)
                && std::fs::metadata(&dir).is_ok_and(|d| d.dev() == meta.dev())
                && match owner {
                    Owner::Anyone => true,
                    Owner::Root => meta.uid() == 0,
                    Owner::Me => meta.uid() == self.me,
                }
        });
        inside.then(|| IconPath::resolved(real))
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
        let is_fallback = source == Source::Symbol(Symbol::App, super::symbols::LINE);
        match self.lookup(source, px, load) {
            Some(raster) => raster,
            None if is_fallback => Rc::new(IconRaster::Mask(vec![0; (px * px) as usize])),
            None => self.fallback(px),
        }
    }

    /// The icon from the cache, else loaded (and kept); None when it failed, now or
    /// earlier in the session (until [`IconLoader::refresh`]).
    fn lookup(
        &mut self,
        source: Source,
        px: u32,
        load: impl FnOnce(&mut Self, u32) -> Option<IconRaster>,
    ) -> Option<Rc<IconRaster>> {
        let px = px.clamp(1, super::MAX_ICON_PX);
        let key = (source, px);
        if let Some(hit) = self.cache.get(&key) {
            return Some(hit);
        }
        if self.failed.contains(&key) {
            return None;
        }
        match load(self, px) {
            Some(raster) => {
                self.stats.rasterised += 1;
                let raster = Rc::new(raster);
                self.cache.insert(key, raster.clone());
                Some(raster)
            }
            None => {
                self.stats.failed += 1;
                self.failed.insert(key);
                None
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
    line: u16,
}

impl SymbolIcon {
    pub fn new(loader: Rc<RefCell<IconLoader>>, symbol: Symbol) -> Rc<Self> {
        Self::lined(loader, symbol, super::symbols::LINE)
    }

    /// With another line than the usual one, in hundredths on the 24 grid.
    pub fn lined(loader: Rc<RefCell<IconLoader>>, symbol: Symbol, line: u16) -> Rc<Self> {
        Rc::new(Self {
            loader,
            symbol,
            line,
        })
    }
}

/// The ring of something at work (docs/design.md, "BUTTONS"): a pale round and a quarter
/// of it full, in the tint it is given.
pub struct WorkingRing;

impl IconSource for WorkingRing {
    fn raster(&self, px: u32, _scale: f32) -> Option<Rc<IconRaster>> {
        const RING: &[u8] = br##"<svg xmlns="http://www.w3.org/2000/svg" width="24" height="24" viewBox="0 0 24 24" fill="none" stroke="#fff" stroke-width="2.6" stroke-linecap="round"><circle cx="12" cy="12" r="9" opacity=".22"/><path d="M12 3a9 9 0 0 1 9 9"/></svg>"##;
        let drawn = super::svg::render(RING, px, super::svg::GUARD).ok()?;
        Some(Rc::new(mask(drawn)))
    }
}

impl IconSource for SymbolIcon {
    fn raster(&self, px: u32, _scale: f32) -> Option<Rc<IconRaster>> {
        let mut loader = self.loader.borrow_mut();
        Some(loader.symbol_lined(self.symbol, self.line, px))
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
